import { invoke } from '@tauri-apps/api/core'

export const directMkv = entry => !!entry?.mediaBytes && !entry.requiresRemux && /\.mkv$/i.test(entry.path)

export function selectStreams({ video, audio }, preferred, supported) {
  const canPlay = track => !!track?.mime && supported(track.mime)
  if (!canPlay(video)) throw Error(`系统不支持此视频编码（${video.codec?.toUpperCase() || '未知'}）`)
  const tracks = audio.map(track => ({ ...track, disabled:!canPlay(track) }))
  const index = canPlay(audio[preferred]) ? preferred : audio.findIndex(canPlay)
  if (audio.length && index < 0) throw Error('系统不支持此 MKV 的音轨')
  return { tracks, index:Math.max(0, index) }
}

export function containsTime(ranges, time) {
  for (let i = 0; i < ranges.length; i++) {
    if (ranges.start(i) <= time + .05 && time < ranges.end(i)) return true
  }
  return false
}

// One MediaSource per video element. Only this thread owns the short-lived
// session token. A seek outside buffered data discards the previous worker.
export function playMkv(element, { session, size, privateVideo = false, track = 0, onTracks, onError }) {
  let closed = false, worker, url, timer, seekTimer, ended = false
  const buffers = new Map()
  let media, WorkerClass
  function dispose() {
    if (closed) return
    closed = true
    clearTimeout(timer)
    clearTimeout(seekTimer)
    worker?.terminate()
    element.removeEventListener('seeking', seek)
    element.removeEventListener('timeupdate', advance)
    element.removeEventListener('loadeddata', ready)
    element.removeEventListener('seeked', ready)
    element.removeEventListener('error', mediaError)
    if (url) {
      if (element.getAttribute('src') === url) {
        element.removeAttribute('src')
        element.load()
      }
      URL.revokeObjectURL(url)
    }
    buffers.clear()
  }
  function fail(error) {
    if (closed) return
    dispose()
    onError(error?.message || '无法读取 MKV')
  }
  function mediaError() { fail(Error('系统无法解码此 MKV')) }
  function ready() { clearTimeout(timer) }
  function advance() {
    if (closed || !worker || media.readyState === 'closed') return
    // Removing a range reopens an ended MediaSource when seeking back.
    if (ended && media.readyState === 'ended') return
    try {
      for (const state of buffers.values()) {
        const { buffer, pending } = state
        if (buffer.updating) continue
        const ranges = buffer.buffered
        const time = element.currentTime
        if (state.reset) {
          state.reset = false
          if (ranges.length) {
            buffer.remove(0, Infinity)
            continue
          }
        }
        if (ranges.length && ranges.start(0) < time - 12) {
          buffer.remove(0, time - 6)
          continue
        }
        if (!pending) continue
        if (pending.data) {
          try {
            buffer.appendBuffer(pending.data)
            pending.data = null
          } catch (error) {
            if (error.name !== 'QuotaExceededError' || !ranges.length) throw error
            if (ranges.start(0) < time - 3) buffer.remove(0, time - 2)
            else if (ranges.end(ranges.length - 1) <= time + .5) throw error
          }
        } else if (!ranges.length || ranges.end(ranges.length - 1) < time + 15) {
          state.pending = null
          worker.postMessage({ id:pending.id })
        }
      }
      if (ended && [...buffers.values()].every(s => !s.buffer.updating)) media.endOfStream()
    } catch (error) { fail(error) }
  }
  function start(time) {
    if (closed) return
    ended = false
    clearTimeout(timer)
    timer = setTimeout(() => fail(Error('MKV 读取超时')), 30000)
    const current = worker = new WorkerClass()
    current.onerror = () => { if (worker === current) fail(Error('MKV 读取组件启动失败')) }
    current.onmessage = async ({ data }) => {
      if (closed || current !== worker) return
      try {
        const { type, id } = data
        if (type === 'read') {
          const chunk = await invoke('read_mkv', {
            session, private:privateVideo, start:data.start, length:data.length
          })
          if (closed || current !== worker) return
          const bytes = chunk instanceof ArrayBuffer ? chunk : new Uint8Array(chunk).buffer
          current.postMessage({ id, chunk:bytes }, [bytes])
        } else if (type === 'tracks') {
          const { tracks, index } = selectStreams(data, track, mime => MediaSource.isTypeSupported(mime))
          track = index
          if (!buffers.size) {
            for (const [kind, stream] of [['video',data.video], ['audio',tracks[index]]]) {
              if (!stream) continue
              const buffer = media.addSourceBuffer(stream.mime)
              buffer.addEventListener('updateend', advance)
              buffer.addEventListener('error', () => fail(Error('系统无法解码 MKV 片段')))
              buffers.set(kind, { buffer })
            }
            media.duration = data.duration
            onTracks?.(tracks, index)
          }
          current.postMessage({ id, index })
        } else if (type === 'append') {
          buffers.get(data.kind).pending = data
          advance()
        } else if (type === 'end') {
          ended = true
          advance()
        } else if (type === 'error') throw Error(data.message)
      } catch (error) { if (current === worker) fail(error) }
    }
    current.postMessage({ type:'play', size, start:time })
  }
  function seek() {
    if (closed || !buffers.size || (worker && containsTime(element.buffered, element.currentTime))) return
    worker?.terminate()
    worker = null
    clearTimeout(seekTimer)
    clearTimeout(timer)
    seekTimer = setTimeout(() => {
      if (closed) return
      try {
        for (const state of buffers.values()) {
          // Let an in-flight append or removal finish. updateend drains the
          // reset before accepting any packets from the new worker.
          state.pending = null
          state.reset = true
        }
        start(element.currentTime)
        advance()
      } catch (error) { fail(error) }
    }, 90)
  }
  try {
    if (!globalThis.MediaSource) throw Error('系统缺少分段播放支持')
    media = new MediaSource()
    timer = setTimeout(() => fail(Error('MKV 读取超时')), 30000)
    media.addEventListener('sourceopen', () => {
      // A bundled Blob worker also works on WebKit's custom tauri:// origin.
      import('./mkv-worker.js?worker&inline').then(module => {
        WorkerClass = module.default
        if (!closed) start(0)
      }).catch(fail)
    }, { once:true })
    element.addEventListener('timeupdate', advance)
    element.addEventListener('seeking', seek)
    element.addEventListener('loadeddata', ready)
    element.addEventListener('seeked', ready)
    element.addEventListener('error', mediaError)
    url = URL.createObjectURL(media)
    element.src = url
  } catch (error) { queueMicrotask(() => fail(error)) }
  return dispose
}
