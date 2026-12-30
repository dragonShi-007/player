// Local, extractive summary. A chapter always quotes the transcript and keeps its timestamp.
const stop = new Set('不是 一个 我们 这个 那个 然后 就是 他们 什么 可以 因为 所以 the this that with from have and you for are was und ein les des'.split(' '))
function tokens(text) {
  const parts = text.toLocaleLowerCase().match(/[\p{Script=Han}]+|[\p{Letter}\p{Number}]{2,}/gu) || []
  return [...new Set(parts.flatMap(word => {
    if (!/\p{Script=Han}/u.test(word)) return [word]
    if (typeof Intl.Segmenter === 'function') {
      segmenter ??= new Intl.Segmenter('zh', {granularity:'word'})
      return [...segmenter.segment(word)].map(part => part.segment)
    }
    return Array.from({length:word.length-1}, (_,i) => word.slice(i,i+2))
  }).filter(word => word.length > 1 && !stop.has(word)))]
}
let segmenter
export function outline(rows) {
  const lines = rows.filter(r => Number.isFinite(r.start) && (r.zh || r.text || r.en))
  if (!lines.length) return {keywords:[],chapters:[]}
  const count = Math.min(10, Math.ceil(lines.length/12))
  const groups = Array.from({length:count}, () => [])
  const frequency = new Map()
  // Sample evenly for very long films so opening the panel has bounded work.
  for (let i=0; i<lines.length; i+=Math.ceil(lines.length/600)) {
    const row = lines[i], text = (row.zh || row.text || row.en).slice(0,240)
    const words = tokens(text)
    for (const word of words) frequency.set(word, (frequency.get(word) || 0)+1)
    groups[Math.floor(i*count/lines.length)].push({ text, start:row.start, words })
  }
  const score = row => row.words.reduce((n,word) => n+Math.log1p(frequency.get(word)),0) / Math.sqrt(1+row.words.length)
  return {
    keywords:[...frequency.keys()].sort((a,b)=>frequency.get(b)-frequency.get(a)).slice(0,7),
    chapters:groups.map(group => {
      const key = group.reduce((a,b)=>score(a)>=score(b)?a:b)
      return {start:group[0].start, quote:key.start, text:key.text}
    })
  }
}
