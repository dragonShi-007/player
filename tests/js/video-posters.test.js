import assert from 'node:assert/strict'
import test from 'node:test'
import { setImmediate as tick } from 'node:timers/promises'
import { posterQueue } from '../../src/learning/video-posters.js'

test('封面串行按需读取，重复请求只解码一次，滚出可视区域的任务会跳过', async () => {
  const reads = [], shown = []
  let finish
  const queue = posterQueue(id => {
    reads.push(id)
    return new Promise(resolve => { finish = resolve })
  })
  const first = {id:'a',positionKey:'old'}
  queue.request(first, image => shown.push(image))
  const cancel = queue.request(first, assert.fail)
  queue.request({id:'b'}, assert.fail)()
  queue.request({id:'c'}, image => shown.push(image))
  cancel()
  assert.deepEqual(reads, ['a'])
  finish('first')
  await tick()
  assert.deepEqual(reads, ['a','c'])
  finish('third')
  await tick()
  assert.deepEqual(shown, ['first','third'])
})

test('封面缓存有上限，同一视频更换文件后重新读取，失败可重试', async () => {
  let reads = 0
  const queue = posterQueue(async () => {
    if (++reads === 1) throw Error('offline')
    return String(reads)
  }, 1)
  const results = []
  for (const positionKey of ['a','a','a','b','a']) {
    queue.request({id:'clip',positionKey}, image => results.push(image))
    await tick()
  }
  assert.deepEqual(results, ['2','2','3','4'])
})

test('锁定时清除封面缓存和队列，延迟返回的画面不会交给新会话', async () => {
  const done = [], shown = []
  const queue = posterQueue(() => new Promise(resolve => done.push(resolve)))
  queue.request({id:'one'}, image => shown.push(image))
  done.shift()('old')
  await tick()
  queue.request({id:'two'}, assert.fail)
  queue.request({id:'three'}, assert.fail)
  queue.clear()
  queue.request({id:'one'}, image => shown.push(image))
  done.shift()('stale')
  await tick()
  done.shift()('new')
  await tick()
  assert.deepEqual(shown, ['old','new'])
})
