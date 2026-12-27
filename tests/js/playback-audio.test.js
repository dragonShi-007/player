import test from 'node:test'
import assert from 'node:assert/strict'
import { createAudioMonitor } from '../../src/learning/playback-audio.js'

function check(overrides, track = {}) {
  const video = { videoWidth: 1920, volume: 1, readyState: 4, webkitAudioDecodedByteCount: 0, ...overrides }
  const monitor = createAudioMonitor()
  return (time, changes = {}) => monitor.missing(Object.assign(video, { currentTime: time }, changes), track)
}

test('原片有音轨时，连续播放三秒仍无解码才判定异常', () => {
  for (const state of [{}, { audioTracks: [], webkitAudioDecodedByteCount: undefined }]) {
    const missing = check(state)
    assert.equal(missing(0), false)
    assert.equal(missing(2.9), false)
    assert.equal(missing(3.1), true)
  }
})

test('没有音轨、播放状态未知、有效静音片段或用户静音都不应启动转换', () => {
  for (const state of [
    { webkitAudioDecodedByteCount: undefined }, { webkitAudioDecodedByteCount: 100 },
    { audioTracks: [{}] }, { audioTracks: [], webkitAudioDecodedByteCount: 100 },
    { muted: true }, { volume: 0 }, { paused: true }, { ended: true },
    { readyState: 1 }, { videoWidth: 0 }, { seeking: true }
  ]) {
    const missing = check(state)
    assert.equal(missing(0), false)
    assert.equal(missing(9), false)
  }
  const silent = check({}, null)
  assert.equal(silent(0), false)
  assert.equal(silent(10), false)
})

test('音轨延迟、跳转、暂停和解码恢复都会影响观察窗口', () => {
  const missing = check({}, { startSeconds: 12 })
  assert.equal(missing(1), false)
  assert.equal(missing(10), false)
  assert.equal(missing(12), false)
  assert.equal(missing(13, { paused: true }), false)
  assert.equal(missing(14, { paused: false }), false)
  assert.equal(missing(80, { seeking: true }), false)
  assert.equal(missing(81, { seeking: false }), false)
  assert.equal(missing(83), false)
  assert.equal(missing(84, { webkitAudioDecodedByteCount: 100 }), false)
})
