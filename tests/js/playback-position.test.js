import assert from 'node:assert/strict'
import test from 'node:test'
import { browserFileId, playbackPosition, positionTracker } from '../../src/learning/playback-position.js'

function storage(context) {
  const values = new Map()
  const saved = Object.getOwnPropertyDescriptor(globalThis, 'localStorage')
  Object.defineProperty(globalThis, 'localStorage', { configurable: true, value: {
    getItem: key => values.get(key), setItem: (key, value) => values.set(key, value)
  } })
  context.after(() => {
    if (saved) Object.defineProperty(globalThis, 'localStorage', saved)
    else delete globalThis.localStorage
  })
  return values
}

test('播放进度仅在有效元数据就绪后恢复一次，切换音轨不重新跳转', context => {
  storage(context)
  const first = playbackPosition('a')
  first.restore(3600)
  first.save(241.5, 3600, true)
  const next = playbackPosition('a')
  next.save(0, 3600, true)
  assert.equal(next.restore(NaN), 0)
  assert.equal(next.restore(3600), 241.5)
  assert.equal(next.restore(3600), 0)
  assert.equal(playbackPosition('b').restore(3600), 0)
  next.finish()
  next.save(241, 3600, true)
  assert.equal(playbackPosition('a').restore(3600), 0)
  next.replay()
  next.save(60, 3600, true)
  assert.equal(playbackPosition('a').restore(3600), 60)
})

test('视频保留开头和临近结尾的进度，忽略无效数值，历史最多保留 200 条', context => {
  const values = storage(context)
  const item = playbackPosition('a')
  item.restore(300)
  item.save(40, 300)
  assert.equal(values.size, 0)
  for (const time of [1, 291, 300, NaN, Infinity]) {
    item.save(time, 300, true)
    assert.equal(playbackPosition('a').restore(300), time < 300 ? time : 0)
  }
  for (let i = 0; i < 203; i++) {
    const current = playbackPosition(String(i))
    current.restore(300)
    current.save(8, 300, true)
  }
  assert.equal(playbackPosition('0').restore(300), 0)
  assert.equal(playbackPosition('3').restore(300), 8)
  assert.equal(JSON.parse([...values.values()][0]).length, 200)
})

test('视频库恢复磁盘进度、迁移入库前的进度，播放完毕后同步归零', context => {
  storage(context)
  const times = []
  const first = playbackPosition('first', { position: 53 }, time => times.push(time))
  assert.equal(first.restore(200), 53)
  first.save(74.25, 200, true)
  assert.equal(playbackPosition('moved', { previousKey: 'first' }).restore(200), 74.25)
  first.finish()
  assert.deepEqual(times, [74.25, 0])
  assert.equal(playbackPosition('first', { position: 53 }).restore(200), 0)
})

test('浏览器用文件名、大小和修改时间的摘要区分版本，存储不可写时仍能播放', async context => {
  storage(context)
  const file = { name: '本地.mp4', size: 90, lastModified: 100 }
  const key = await browserFileId(file)
  assert.match(key, /^[a-f0-9]{64}$/)
  assert.notEqual(key, await browserFileId({ ...file, lastModified: 101 }))
  globalThis.localStorage.setItem = () => { throw new Error('quota') }
  const position = playbackPosition(key)
  assert.equal(position.restore(80), 0)
  position.save(45, 80, true)
})

test('隐私进度仅通过会话读写，暂停、续播及播完归零均不访问公开历史', context => {
  const values = storage(context)
  let reads = 0
  globalThis.localStorage.getItem = () => { reads++; return null }
  const saved = []
  const session = positionTracker(() => 42, time => saved.push(time))
  session.save(0, 100, true)
  assert.equal(session.restore(NaN), 0)
  assert.equal(session.restore(100), 42)
  assert.equal(session.restore(100), 0)
  session.save(43, 100)
  session.save(44, 100, true)
  session.finish()
  session.save(99, 100, true)
  session.replay()
  session.save(2, 100, true)
  assert.deepEqual(saved, [44, 0, 2])
  assert.equal(reads, 0)
  assert.equal(values.size, 0)
})
