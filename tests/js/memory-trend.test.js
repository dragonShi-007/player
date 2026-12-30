import test from 'node:test'
import assert from 'node:assert/strict'
import { memoryTrend } from '../../src/learning/memory-trend.js'

test('仅提示持续内存增长，单次加载和休眠不告警', () => {
  const samples = Array.from({length:16},(_,i)=>({at:i*60000, memoryMiB:180+i*12}))
  assert.ok(memoryTrend(samples))
  assert.ok(!memoryTrend(samples.slice(1)))
  assert.ok(!memoryTrend(samples.map((s,i)=>({...s,memoryMiB:i>4?600:120}))))
  assert.ok(!memoryTrend(samples.map(s=>({...s,at:s.at*2}))))
})
