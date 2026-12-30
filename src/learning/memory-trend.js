// Report sustained growth only. Warm-up or a single allocation is not evidence of a leak.
export function memoryTrend(samples) {
  if (samples.length < 16) return false
  const history = samples.slice(-16)
  const first = history[0], last = history[15]
  if (last.at-first.at < 14*60000 || last.at-first.at > 18*60000) return false
  const floors = [0,4,8,12].map(i=>Math.min(...history.slice(i,i+4).map(s=>s.memoryMiB)))
  return floors[3] - floors[0] >= Math.max(128, floors[0]*.35) &&
    floors.slice(1).every((value,i)=>value > floors[i] + 8)
}
