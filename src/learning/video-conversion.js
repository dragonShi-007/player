import { Channel, convertFileSrc, invoke } from '@tauri-apps/api/core'
import { open } from '@tauri-apps/plugin-dialog'
import { enginePreference, verifyNative } from './native-video.js'
import { bytes, clock } from './media-format.js'
import { directMkv, playMkv } from './mkv-playback.js'
import videoTypes from './video-extensions.json' with { type: 'json' }

// Decode one frame in the same WebView as the player without taking over its
// video element, current time, or audio output. A file header alone is not enough.
function probe(url, signal, entry, onTrack) {
  if (signal.aborted) return Promise.reject(new Error("导入已停止"))
  return new Promise((resolve, reject) => {
    const video = document.createElement('video')
    const timer = setTimeout(failed, 45000)
    let dispose
    function finish() {
      dispose?.()
      clearTimeout(timer)
      signal.removeEventListener('abort', failed)
      video.onerror = video.onloadeddata = video.ondurationchange = video.oncanplay = null
      video.removeAttribute('src')
      video.load()
      video.remove()
    }
    function failed() {
      finish()
      reject(new Error('播放器无法解码转换结果，已保留原文件。'))
    }
    function ready() {
      if (video.readyState < 2 || !video.videoWidth || !Number.isFinite(video.duration) || video.duration <= 0) return
      resolve(video.duration)
      finish()
    }
    video.muted = true
    video.playsInline = true
    video.preload = 'auto'
    video.onerror = failed
    video.onloadeddata = video.ondurationchange = video.oncanplay = ready
    signal.addEventListener('abort', failed, { once: true })
    // WKWebView can defer loading detached videos.
    video.style.cssText = 'position:fixed;width:1px;height:1px;opacity:0;pointer-events:none'
    video.setAttribute('aria-hidden', 'true')
    document.body.append(video)
    if (entry && directMkv(entry)) {
      try {
        dispose = playMkv(video, { session:url, size:entry.mediaBytes, onTracks:(_,index) => onTrack(index), onError:failed })
      } catch { failed() }
    } else video.src = url
  })
}

async function verify(url, signal) {
  const native = convertFileSrc(url.slice(url.lastIndexOf('/') + 1), 'preview')
  if (url.startsWith('preview:')) return probe(native, signal)
  try { return await probe(url, signal) }
  catch (error) {
    if (signal.aborted) throw error
    return probe(native, signal)
  }
}

// Share the first scan with the UI. Even a detached conversion must wait for
// subtitle preservation before the original can be removed.
export function scanCaptions(session) {
  return session.scanning ??= invoke('embedded_subtitles', { sourceUrl: session.url })
    .catch(() => ({ tracks: [], failed: true }))
}

async function reopen(request) {
  // A new process has no filesystem grant for an external, uncommitted input.
  const path = request.original ? await open({
    title: '继续转码，请重新选择原视频', defaultPath: request.original,
    filters: [{ name: '视频', extensions: videoTypes }]
  }) : request.path
  if (!path || (request.original && path !== request.original)) throw new Error('未选择原视频，已停止恢复。')
  const { item, url } = await invoke('open_video_source', { path, onImport:new Channel(() => {}), resumeConversion:true, libraryId: request.original ? null : request.videoId })
  if ((item.previousKey || item.positionKey) !== request.signature) {
    await invoke('release_playback', { id: url })
    throw new Error('视频已变化，请重新打开。')
  }
  return { url, entry: item, source: item.path }
}

export async function interruptConversion(id, task) {
  task.controller?.abort()
  if (task.importing) return invoke('cancel_import', { id })
  if (!task.encoding) {
    await invoke('release_playback', { id })
    if (task.session?.entry.requiresRemux || directMkv(task.session?.entry)) task.session.scanning = null
    return true
  }
  return invoke('release_playback', { id })
}

export async function convertVideo(task) {
  const { request, runId: id } = task
  const controller = task.controller = new AbortController()
  const running = () => task.state === 'running' && !controller.signal.aborted
  if (!task.session) task.session = await reopen(request)
  const session = task.session
  request.path = session.source
  request.videoId = session.entry.id
  // Large MKVs are read once at a time. Don't run a second full-file
  // subtitle demux or launch another embedded engine during remux.
  const captions = session.entry.requiresRemux || directMkv(session.entry) ? null : scanCaptions(session)
  const large = session.entry.bytes >= 1024 ** 3
  task.openingUrl = null
  const sourceUrl = session.url
  let force = request.mode === 'full'
  while (running()) {
    const onProgress = new Channel(event => {
      if (running() && task.encoding) {
        if (event.openingUrl) task.openingUrl = event.openingUrl
        task.progress = Math.min(97, event.progress)
        task.detail = event.detail
      }
    })
    let url
    task.encoding = true
    try {
      url = await invoke('prepare_playback', {
        path: session.source, sourceUrl, id, force, repairAudio: request.mode === 'audio',
        switching: false, audioTrack: null, onProgress
      })
    } finally { task.encoding = false }
    if (!running()) break
    task.detail = '正在验证视频画面和时长…'
    task.progress = 98
    let duration
    try { duration = await verify(url, controller.signal) }
    catch (error) {
      if (!running()) throw error
      await invoke('release_playback', { id })
      if (force || large) throw error
      force = true
      task.progress = 0
      continue
    }
    if (!running()) break
    task.detail = '正在保存内封字幕…'
    await Promise.race([captions || scanCaptions(session),
      new Promise(resolve => controller.signal.addEventListener('abort', resolve, { once: true }))
    ])
    if (!running()) break
    // Once the atomic publication starts, late cancellation must not report
    // that a successfully archived video was cancelled.
    task.state = 'committing'
    task.detail = '正在保存到视频库…'
    let info
    try { info = await invoke('commit_video', { sourceUrl, streamUrl: url, duration }) }
    catch (error) {
      await invoke('release_playback', { id }).catch(() => {})
      throw error
    }
    task.output = { info, url, force }
    return { notice: info.notice || '视频已验证并保存到视频库' }
  }
  throw new Error('转码已停止')
}

export function importProgress(report) {
  let start = performance.now(), phase = '', last = 0
  return new Channel(event => {
    const now = performance.now()
    if (event.phase !== phase || event.done < last) {
      phase = event.phase
      start = now
      last = event.done
    }
    const speed = (event.done - last) * 1000 / (now - start || 1)
    const percent = Math.floor(event.done * 100 / event.total)
    report(phase + ' ' + percent + '% · ' + bytes(event.done) + ' / ' + bytes(event.total)
      + (speed ? ' · ' + bytes(speed) + '/s · 剩余 ' + clock((event.total - event.done) / speed) : ''), percent)
  })
}

export async function importVideo(task) {
  const { request } = task
  const running = () => task.state === 'running'
  if (!task.session) {
    const path = request.original
    if (task.restored) {
      const selected = await open({ defaultPath:path, title:'重新授权原片', filters:[{ name:'视频',extensions:videoTypes }] })
      if (selected !== path) throw new Error('未选择原视频')
      task.restored = false
    }
    if (!running()) return
    task.detail = '正在检测重复视频…'
    const onImport = importProgress((detail, percent) => {
      if (!running()) return
      task.detail = detail
      task.progress = Math.min(percent, 95)
    })
    task.importing = true
    try {
      const opened = await invoke('open_video_source', { path, onImport, importId:task.runId })
      if (opened.duplicate || !opened.item.previousKey) {
        await invoke('release_playback', { id:opened.url })
        return { notice:'已在视频库，跳过重复文件并保留原片' }
      }
      task.session = { url:opened.url, source:opened.item.path, entry:opened.item }
    } finally { task.importing = false }
  }
  if (!running()) return
  const { url, entry } = task.session
  task.detail = '正在验证首帧…'
  const controller = task.controller = new AbortController()
  let duration, directTrack = 0
  const preference = enginePreference()
  const methods = preference === 'mpv' ? ['mpv','system'] : preference === 'auto' ? ['system','mpv'] : ['system']
  for (const method of methods) {
    if (!running()) return
    try {
      if (method === 'mpv') {
        task.detail = '正在使用 libmpv 验证首帧…'
        const info = await verifyNative(url,entry.track)
        duration = info.duration
        directTrack = info.track
      } else {
        duration = directMkv(entry)
          ? await probe(url,controller.signal,entry,index => { directTrack = index })
          : await verify(url,controller.signal)
      }
      break
    } catch (error) {
      if (!running()) throw error
    }
  }
  if (!duration && running()) return convertVideo(task)
  if (!running()) return
  task.state = 'committing'
  const info = await invoke('commit_video', { sourceUrl:url, streamUrl:url, duration, directTrack })
  return { notice:info.notice || '已原画入库' }
}
