import test from 'node:test'
import assert from 'node:assert/strict'
import { createQueue, pending } from '../../src/learning/task-queue.js'

const flush = () => new Promise(resolve => setImmediate(resolve))
function setup(storage) {
  const runs = [], reports = [], deleted = []
  const queue = createQueue({
    storage,
    execute: (task, extracted) => new Promise((resolve, reject) =>
      runs.push({ id: task.runId, request: { ...task.request }, extracted, resolve, reject })),
    interrupt: async id => {
      const current = runs.at(-1)
      assert.equal(id, current.id)
      if (current.request.retry) current.resolve({ partial: true })
      else current.reject(new Error('interrupted'))
      return true
    },
    discard: async id => deleted.push(id),
    report: message => reports.push(message)
  })
  const add = (name, audioTrack = 0) => queue.add(name, { path: name, audioTrack })
  return { queue, add, runs, reports, deleted }
}

test('同一视频按音轨排队，暂停当前任务后下一项继续，恢复使用新运行编号', async () => {
  const { queue, add, runs, reports, deleted } = setup()
  assert.ok(add('film'))
  assert.equal(add('film'), false)
  assert.ok(add('film', 1))
  assert.equal(runs.length, 1)
  const [first, second] = queue.tasks
  await queue.stop(first, true)
  assert.equal(first.state, 'paused')
  assert.equal(second.state, 'running')
  assert.equal(deleted.length, 0)
  queue.resume(first)
  assert.equal(first.state, 'queued')
  runs[1].resolve({})
  await flush()
  assert.equal(first.state, 'running')
  assert.notEqual(runs[2].id, runs[0].id)
  assert.equal(runs[2].request.taskId, runs[0].request.taskId)
  runs[2].resolve({})
  await flush()
  assert.equal(queue.tasks.filter(pending).length, 0)
  assert.equal(reports.length, 2)
  assert.equal(deleted.length, 2)
  queue.clearFinished()
  assert.equal(queue.tasks.length, 0)
})

test('暂停翻译后恢复为补译，手动取消排队任务不影响运行任务', async () => {
  const { queue, add, runs, reports } = setup()
  add('song', null)
  add('movie')
  const [song, movie] = queue.tasks
  runs[0].extracted()
  await queue.stop(movie, true)
  await queue.stop(movie, false)
  assert.equal(song.state, 'running')
  assert.equal(movie.state, 'cancelled')
  runs[0].request.retry = true
  await queue.stop(song, true)
  assert.equal(song.state, 'paused')
  assert.equal(reports.length, 0)
  queue.resume(song)
  assert.equal(runs[1].request.retry, true)
  await queue.stop(song, false)
  assert.equal(song.state, 'cancelled')
  assert.equal(runs.length, 2)
})

test('重启后可逐项继续，失败后释放队列并通知，任务数据不含字幕全文', async () => {
  const storage = { setItem(k, v) { this.raw = v }, getItem() { return this.raw } }
  const original = setup(storage)
  original.add('film')
  original.add('song', null)
  original.queue.tasks[0].live = { text: 'private' }
  original.runs[0].extracted()
  assert.doesNotMatch(storage.raw, /private/)
  const { queue, runs, reports } = setup(storage)
  assert.deepEqual(queue.tasks.map(t => t.state), ['paused', 'paused'])
  queue.resume(queue.tasks[0])
  queue.resume(queue.tasks[1])
  assert.equal(runs[0].request.retry, true)
  runs[0].reject(new Error('file missing'))
  await flush()
  assert.match(reports[0], /film.*file missing/)
  assert.equal(runs[1].request.path, 'song')
  runs[1].resolve({})
  await flush()
  assert.match(reports[1], /song.*歌词/)
  assert.equal(storage.raw, '[]')
})

test('转码占用对应视频，切走、暂停和恢复都不持久化播放会话', async () => {
  const storage = { setItem(k, v) { this.raw = v }, getItem() { return this.raw } }
  const { queue, runs, add } = setup(storage)
  const session = { url: 'temporary-stream', source: 'video' }
  assert.ok(queue.add('film', { kind: 'conversion', path: 'video', videoId: 'a', mode: 'full' }, session))
  const conversion = queue.tasks[0]
  assert.equal(conversion.session, session)
  assert.equal(add('video', 1), false)
  assert.ok(add('music', null))
  await queue.stop(conversion, true)
  assert.equal(conversion.state, 'paused')
  assert.match(conversion.detail, /重新编码/)
  assert.equal(runs[1].request.path, 'music')
  assert.doesNotMatch(storage.raw, /temporary-stream/)
  const restored = setup(storage)
  assert.equal(restored.queue.tasks[0].request.kind, 'conversion')
  assert.equal(restored.queue.tasks[0].state, 'paused')
  assert.equal(restored.queue.tasks[0].session, undefined)
  queue.resume(conversion)
  runs[1].resolve({})
  await flush()
  assert.equal(runs[2].request.mode, 'full')
  conversion.state = 'committing'
  await queue.stop(conversion, false)
  runs[2].resolve({})
  await flush()
  assert.equal(conversion.state, 'completed')
})

test('批量导入先排重，暂停后让出队列，单个失败不阻塞下一个文件', async () => {
  const { queue, runs } = setup()
  const files = ['a','b','a','c'].map(name => ({ name, path:name+'.mkv' }))
  assert.equal(queue.addVideos(files),3)
  assert.equal(queue.addVideos(files),0)
  assert.equal(runs.length,1)
  assert.equal(runs[0].request.batch,true)
  await queue.stop(queue.tasks[0],true)
  await flush()
  assert.equal(queue.tasks[0].state,'paused')
  assert.equal(runs[1].request.original,'b.mkv')
  runs[1].reject(Error('无法解码'))
  await flush()
  assert.equal(queue.tasks[1].state,'failed')
  assert.equal(runs[2].request.original,'c.mkv')
  runs[2].resolve({})
  await flush()
  assert.equal(queue.tasks[2].state,'completed')
})
