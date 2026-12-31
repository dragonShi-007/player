import { test } from 'node:test'
import assert from 'node:assert/strict'
import { appendBlock, Gapless } from '../../src/learning/gapless.js'

test('无缝播放以 PCM 样本数连接两首歌并保持声道顺序', () => {
  const starts = [], samples = []
  const ctx = {currentTime:1,
    createBuffer:(_,length) => ({ getChannelData:() => {const a = new Float32Array(length); samples.push(a); return a} }),
    createBufferSource:() => ({connect(){},start(t){starts.push(t)}})}
  const a = appendBlock(ctx,{},new Float32Array([1,0,.5,-.5]).buffer,2)
  const b = appendBlock(ctx,{},new Float32Array([0,0]).buffer,a.end)
  assert.deepEqual([...samples[0]],[1,.5])
  assert.deepEqual([...samples[1]],[0,-.5])
  assert.equal(starts[1],2 + 2/48000)
  assert.equal(b.start,a.end)
})
test('队列变动时丢弃已经排程的旧下一首', () => {
  let stopped = false
  const p = Object.assign(Object.create(Gapless.prototype),{context:{currentTime:2},end:12,boundary:10,next:{path:'old',nodes:[{stop(){stopped=true}}]}})
  p.tick('new')
  assert.ok(stopped)
  assert.equal(p.end,10)
  p.next = {path:'new',finished:true}
  p.end = 11
  p.context.currentTime = 10
  assert.equal(p.tick('new'),'advance')
  assert.equal(p.position,0)
  assert.equal(p.boundary,11)
})
