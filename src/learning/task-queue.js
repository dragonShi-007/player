import { shallowReactive } from 'vue'

const storageKey = 'background-ai-v1'
const finalStates = new Set(['completed', 'failed', 'cancelled'])
export const pending = task => !finalStates.has(task.state)
export const belongsTo = (task, path, track) =>
  task.request.kind !== 'conversion' && task.request.path === path && task.request.audioTrack === track

// crypto.randomUUID is absent on some older WKWebViews.
function uuid() {
  const bytes = crypto.getRandomValues(new Uint8Array(16))
  bytes[6] = (bytes[6] & 15) | 64
  bytes[8] = (bytes[8] & 63) | 128
  return Array.from(bytes, (n, i) =>
    ([4, 6, 8, 10].includes(i) ? '-' : '') + n.toString(16).padStart(2, '0')).join('')
}

// One inference worker at a time. A pause releases the worker, so other
// items can proceed. A fresh run ID prevents late stops hitting the next run.
export function createQueue({ execute, interrupt, discard, report, storage }) {
  const tasks = shallowReactive([])
  let running = null
  let storageWarning = false

  function persist() {
    try {
      storage?.setItem(storageKey, JSON.stringify(tasks.filter(pending).map(({ name, request, progress }) =>
        ({ name, request, progress }))))
    } catch {
      if (!storageWarning) report('无法记录后台任务，退出前请处理完队列。')
      storageWarning = true
    }
  }
  try {
    const saved = JSON.parse(storage?.getItem(storageKey) || '[]')
    for (const { name, request, progress } of saved) {
      if (typeof name !== 'string' || typeof request?.path !== 'string' ||
          typeof request.taskId !== 'string' || tasks.some(t => t.request.taskId === request.taskId)) continue
      tasks.push(shallowReactive({ name, request, progress, restored:true, state: 'paused', detail: '上次退出时未完成，可继续' }))
    }
  } catch { report('未能恢复上次的任务队列。') }

  function finish(task, state, detail) {
    Object.assign(task, { state, detail, live: null })
    if (state === 'completed') task.progress = 100
    if (state !== 'paused') {
      void discard(task.request.taskId, task).catch(report)
      if (state !== 'cancelled') report('《' + task.name + '》' + detail, true)
      const history = tasks.filter(t => !pending(t))
      if (history.length > 30) tasks.splice(tasks.indexOf(history[0]), 1)
    }
    persist()
  }

  async function pump() {
    if (running) return
    const task = tasks.find(t => t.state === 'queued')
    if (!task) return
    running = task
    task.state = 'running'
    task.runId = uuid()
    const converting = task.request.kind === 'conversion'
    if (converting) task.progress = 0
    task.detail = converting ? '正在准备视频转换…' : task.request.retry ? '正在准备补译…' : '正在准备识别…'
    persist()
    let result, failure
    try {
      result = await execute(task, () => {
        if (!task.request.retry) {
          task.request.retry = true
          persist()
        }
      })
    } catch (error) { failure = error?.message || String(error) }
    if (task.state === 'cancelling') finish(task, 'cancelled', '已取消')
    else if (task.state === 'pausing' && (!result || result.partial)) {
      finish(task, 'paused', task.request.batch ? '导入已暂停，继续时将重新验证' : converting ? '已暂停，继续时将重新编码' : task.request.retry ? '已暂停，继续时补译剩余句子' : '已暂停，继续时从已保存的句子接着识别')
    } else if (failure) finish(task, 'failed', '处理失败，' + failure)
    else {
      const kind = converting ? '视频转码' : task.request.audioTrack === null ? '歌词' : '字幕'
      const detail = result?.notice || (result?.partial ? '原文已保存，可继续补译' : kind + '任务已完成')
      finish(task, 'completed', detail)
    }
    running = null
    void pump()
  }
  function add(name, request, session = null) {
    if (tasks.some(t => pending(t) && t.request.path === request.path &&
      (request.kind === 'conversion' || t.request.kind === 'conversion' || t.request.audioTrack === request.audioTrack))) return false
    tasks.push(shallowReactive({ name, session, request: { ...request, taskId: uuid() },
      state: 'queued', progress: 0, detail: '等待处理' }))
    persist()
    void pump()
    return true
  }
  function addVideos(files) {
    const seen = new Set(tasks.filter(pending).map(t => t.request.original || t.request.path))
    let count = 0
    for (const { name, path } of files) {
      if (seen.has(path)) continue
      seen.add(path)
      const request = { kind:'conversion', batch:true, path, original:path, taskId:uuid(), mode:'remux' }
      tasks.push(shallowReactive({ name, request, state:'queued', progress:0, detail:'等待导入' }))
      count++
    }
    persist()
    void pump()
    return count
  }
  async function stop(task, pause) {
    if (!task || !pending(task)) return
    if (task !== running) {
      finish(task, pause ? 'paused' : 'cancelled', pause ? '已暂停排队' : '已取消')
      return
    }
    if (task.state !== 'running') return
    const id = task.runId
    task.state = pause ? 'pausing' : 'cancelling'
    task.detail = pause ? (task.request.kind === 'conversion' ? '正在暂停转码…' : '正在保存进度…') : '正在取消…'
    try {
      // The IPC call can arrive before Rust finishes validating the media.
      while (task === running && task.runId === id && await interrupt(id, task) === false) {
        await new Promise(resolve => setTimeout(resolve, 100))
      }
    } catch (error) {
      if (task === running && task.runId === id) {
        task.state = 'running'
        task.detail = '中断失败，任务继续运行'
        report(error)
      }
    }
  }
  function resume(task) {
    if (task.state !== 'paused') return
    task.state = 'queued'
    task.detail = '等待继续'
    persist()
    void pump()
  }
  function clearFinished() {
    for (let i = tasks.length - 1; i >= 0; i--) if (!pending(tasks[i])) tasks.splice(i, 1)
  }
  return { tasks, add, addVideos, stop, resume, clearFinished }
}
