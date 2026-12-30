import { applyCorrections, correction, validTiming } from './corrections.js'

// Equal, non-repeated lines are anchors. Do not infer a rate change from clustered matches.
function anchors(rows) {
  const unique = new Map()
  for (const row of rows) {
    const key = row.text.normalize('NFKC').toLowerCase().replace(/[\s\p{P}]/gu,'')
    if (key.length >= 5) unique.set(key, unique.has(key) ? null : row.start)
  }
  return unique
}
const median = a => a.sort((x,y) => x-y)[Math.floor(a.length/2)]

export function alignment(rows, speech) {
  const target = anchors(speech)
  const pairs = [...anchors(rows)].filter(([k,x])=>x != null && target.get(k) != null)
    .map(([k,x])=>[x,target.get(k)])
  if (pairs.length < 3) throw Error('至少需要三句能唯一匹配的原文，请检查语言或使用逐句校时。')
  const span = pairs[pairs.length-1][0] - pairs[0][0]
  const slopes = []
  if (span >= 120 && pairs.length >= 5) {
    const edge = Math.ceil(pairs.length/3)
    const step = Math.ceil(edge/20)
    for (let i=0;i<edge;i+=step) {
      for (let j=pairs.length-1;j>=pairs.length-edge;j-=step) {
        const [x,y] = pairs[i], [a,b] = pairs[j]
        if (a-x > span/2) slopes.push((b-y)/(a-x))
      }
    }
  }
  const rate = slopes.length ? median(slopes) : 1
  const offset = median(pairs.map(([x,y])=>y-rate*x))
  const matches = pairs.filter(([x,y])=>Math.abs(y-rate*x-offset)<.6).length
  if (Math.abs(rate-1)>.06 || matches < Math.max(3, pairs.length*.75)) {
    throw Error('匹配时间不稳定，已保留原时间轴。')
  }
  return { rate, offset, matches }
}
export function alignCaptions(data, plan, duration, key, storage) {
  const patches = JSON.parse(storage.getItem(key) || '{}')
  const segments = data.segments.map(r=>r.unedited || r)
  const adjust = t => Math.max(0,Math.min(duration,t*plan.rate+plan.offset))
  for (const row of data.segments) {
    const orig = row.unedited || row
    const timing = { start:adjust(row.start), end:adjust(row.end), originalEnd:orig.end }
    if (!validTiming(timing)) throw Error('有字幕超出视频时长，已保留原时间轴。')
    patches[row.id] = { ...correction(orig, data.language, row.text, row.zh || ''), timing }
  }
  const updated = applyCorrections({...data,segments}, patches)
  if (updated.segments.some(r=>r.start!==patches[r.id].timing.start || r.end!==patches[r.id].timing.end)) {
    throw Error('字幕区间重叠，已保留原时间轴。')
  }
  storage.setItem(key,JSON.stringify(patches))
  return updated
}
