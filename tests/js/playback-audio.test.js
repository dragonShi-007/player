import test from 'node:test'
import assert from 'node:assert/strict'
import { createAudioMonitor, applyMediaVolume, nativeVolume } from '../../src/learning/playback-audio.js'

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

test('设备音量只读时，加载和手动调整均不会抛出异常，避免相同音量重复写入', () => {
  let writes = 0
  const media = { get volume() { return 1 }, set volume(value) { writes++; throw Error('unsupported') } }
  assert.equal(applyMediaVolume(media, 1), true)
  assert.equal(writes, 0)
  assert.equal(applyMediaVolume(media, .5), false)
  assert.equal(writes, 1)
  assert.equal(applyMediaVolume({volume:1}, .3), true)
})

test('仅在音频输出就绪后静默恢复音量，连续失败有上限，手动失败回到设备音量', async () => {
  const writes = [], rejected = []
  const volume = nativeVolume(v => { writes.push(v); throw Error('unsupported') }, v => rejected.push(v))
  await volume.restore({ state:1, volume:10 }, 80)
  await volume.restore({ state:3, volume:-1 }, 80)
  assert.deepEqual(writes, [])
  for (let i=0; i<10; i++) await volume.restore({ state:3, volume:20 }, 80)
  assert.deepEqual(writes, [80,80,80])
  assert.deepEqual(rejected, [])
  await volume.change(75)
  assert.deepEqual(rejected, [20])
})

test('音量已同步时无需再恢复，快速拖动合并为最后一个值，换歌后忽略旧错误', async () => {
  const writes = [], errors = []
  let finish
  const volume = nativeVolume(v => {
    writes.push(v)
    if (v === 50) return new Promise(resolve => { finish = resolve })
    if (v === 60) return Promise.reject(Error('closed'))
  }, v => errors.push(v))
  await volume.restore({ state:3, volume:80 }, 80)
  await volume.restore({ state:3, volume:65 }, 80)
  const request = volume.change(50)
  await volume.change(65)
  await volume.change(75)
  finish()
  await request
  assert.deepEqual(writes, [50,75])
  const last = volume.change(60)
  volume.stop()
  await last
  assert.deepEqual(errors, [])
})

test('音频设备尚未报告音量时，手动调整失败仍保留之前的设置', async () => {
  let restored
  const volume = nativeVolume(() => { throw Error('unsupported') }, v => { restored = v }, 65)
  await volume.restore({ state:3, volume:-1 }, 65)
  await volume.change(0)
  assert.equal(restored, 65)
})
