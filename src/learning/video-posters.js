export const posterKey = Symbol('video posters')

// Each media browser owns its queue. Leaving the page cancels queued work,
// and a late response can never repopulate a deleted or protected card.
export function posterQueue(read, capacity = 32) {
  const cache = new Map(), pending = new Map()
  let running = false
  async function pump() {
    if (running) return
    running = true
    try {
      while (pending.size) {
        const [key, job] = pending.entries().next().value
        let url
        try { url = await read(job.id) } catch { /* Keep the fallback art. */ }
        if (pending.get(key) !== job) continue
        pending.delete(key)
        if (!url) continue
        cache.set(key, url)
        if (cache.size > capacity) cache.delete(cache.keys().next().value)
        for (const show of job.listeners) show(url)
      }
    } finally { running = false }
  }
  function request(item, show) {
    const key = JSON.stringify([item.id, item.positionKey])
    if (cache.has(key)) {
      show(cache.get(key))
      return () => {}
    }
    const job = pending.get(key) || { id:item.id, listeners:new Set() }
    job.listeners.add(show)
    pending.set(key,job)
    void pump()
    return () => {
      job.listeners.delete(show)
      if (!job.listeners.size && pending.get(key) === job) pending.delete(key)
    }
  }
  return { request, clear() { cache.clear(); pending.clear() } }
}
