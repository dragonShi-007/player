import test from 'node:test'
import assert from 'node:assert/strict'
import { bandCount, bandLevels, ringLevels } from '../../src/learning/spectrum.js'

const sampleRate = 48000
const bins = 1024

function peakAt(frequency) {
  const midMeter = -78 + 29 - 13.56 - 2.5 * Math.log2(frequency / 100)
  const data = new Float32Array(bins).fill(-Infinity)
  data[Math.round(frequency / (sampleRate / 2 / bins))] = midMeter
  return data
}

function loudest(levels) {
  return levels.indexOf(Math.max(...levels))
}

test('静音时所有频段归零，包括 AnalyserNode 返回的 -Infinity', () => {
  const levels = bandLevels(new Float32Array(bins).fill(-Infinity), sampleRate)
  assert.equal(levels.length, bandCount)
  assert.ok(levels.every(level => level === 0))
})

test('单个频率落在对数刻度对应的频段，从低频到高频都不挤在同一格', () => {
  const found = [60, 200, 800, 2500, 5000, 6500].map(frequency => {
    const levels = bandLevels(peakAt(frequency), sampleRate)
    assert.ok(Math.max(...levels) < 1, `${frequency} Hz 不应满格`)
    const expected = bandCount * Math.log(frequency / 45) / Math.log(7000 / 45)
    assert.ok(Math.abs(loudest(levels) + 0.5 - expected) <= 2, `${frequency} Hz 落在第 ${loudest(levels)} 格，应接近 ${expected.toFixed(1)}`)
    return loudest(levels)
  })
  assert.deepEqual(found, [...found].sort((left, right) => left - right))
  assert.equal(new Set(found).size, found.length)
})

test('低采样率设备也不会读到频谱数组之外', () => {
  const levels = bandLevels(new Float32Array(256).fill(-60), 8000)
  assert.ok(levels.every(level => Number.isFinite(level) && level >= 0 && level <= 1))
})

test('环形频谱在相邻频段间插值，末尾平滑接回第一个频段', () => {
  const output = new Float32Array(8)
  assert.equal(ringLevels([1, 0, 0.5, 0], output), output)
  assert.deepEqual([...output], [1, 0.5, 0, 0.25, 0.5, 0.25, 0, 0.5])
})

test('环形频谱保留静音和满幅，不添加模拟音量', () => {
  const levels = new Float32Array(bandCount)
  assert.ok(ringLevels(levels).every(value => value === 0))
  assert.ok(ringLevels(levels.fill(1)).every(value => value === 1))
})
