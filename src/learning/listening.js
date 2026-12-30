const pad = n => String(n).padStart(2,'0')
export function dateKey(date) {
  return date.getFullYear() + '-' + pad(date.getMonth()+1) + '-' + pad(date.getDate())
}

export function listeningDuration(ms) {
  if (ms > 0 && ms < 1000) return '不足 1 秒'
  const s = Math.floor(ms/1000)
  if (s >= 3600) return Math.floor(s/3600)+' 小时 '+Math.floor(s%3600/60)+' 分'
  if (s >= 60) return Math.floor(s/60)+' 分 '+s%60+' 秒'
  return s+' 秒'
}

// Only credit time when the playhead advanced. Cap stalls by media time and jumps by wall time.
export function listeningInterval(last, current) {
  const empty = { ms:0, credit:0 }
  if (!last?.playing || last.id !== current.id) return empty
  const wall = current.at - last.at
  const played = Math.round((current.position - last.position)*1000)
  if (wall <= 0 || !Number.isFinite(played) || played <= 0 || played > wall + 1200) return empty
  // LibVLC advances in discrete steps. Keep a bounded allowance for the next poll
  // so alternating short and long updates do not systematically undercount.
  const available = wall + (last.credit || 0)
  const ms = Math.min(played, available)
  return { ms, credit:Math.min(500, available - ms) }
}

export function newStats(data) {
  const days = new Map(), songs = new Map()
  for (const [key, target] of [['days',days],['songs',songs]]) {
    if (!Array.isArray(data?.[key])) continue
    for (const pair of data[key]) {
      if (!Array.isArray(pair) || typeof pair[0] !== 'string' || !Number.isFinite(pair[1]) || pair[1] <= 0) continue
      if (key === 'songs') {
        try {
          const parts = JSON.parse(pair[0])
          if (!Array.isArray(parts) || parts.length !== 2 || parts.some(s=>typeof s !== 'string')) continue
        } catch { continue }
      }
      target.set(pair[0],pair[1])
    }
  }
  return { days, songs }
}

export function recordListening(stats, track, at, ms) {
  const key = JSON.stringify([track.title || '未知歌曲',track.artist || '未知歌手'])
  // Split at local midnight, including a change of year or daylight saving.
  while (ms > 0) {
    const start = new Date(at-ms)
    const midnight = new Date(start.getFullYear(), start.getMonth(), start.getDate()+1)
    const amount = Math.min(ms, midnight.getTime() - start.getTime())
    const year = String(start.getFullYear())
    if (!stats.has(year)) stats.set(year,newStats())
    const {days,songs} = stats.get(year)
    days.set(dateKey(start), (days.get(dateKey(start)) || 0) + amount)
    songs.set(key, (songs.get(key) || 0) + amount)
    ms -= amount
  }
}

export function rankings(year) {
  const artists = new Map(), songs = []
  let total = 0
  for (const [key, ms] of year?.songs || []) {
    const [title,artist] = JSON.parse(key)
    artists.set(artist, (artists.get(artist) || 0) + ms)
    total += ms
    songs.push({title,artist,ms})
  }
  const longest = (a,b) => b.ms - a.ms || a.title.localeCompare(b.title)
  return { total, songs:songs.sort(longest), artists:[...artists].map(([title,ms])=>({title,ms})).sort(longest) }
}
