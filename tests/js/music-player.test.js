import { test } from 'node:test'
import assert from 'node:assert/strict'
import { createPlayOrder, musicPreferences, coverHue } from '../../src/learning/music-player.js'

test('顺序播放在末尾停止，列表循环回到第一首，单曲循环不阻止手动切歌', () => {
  const step = createPlayOrder()
  const paths = ['a', 'b', 'c']
  assert.equal(step(paths, 'a', 'sequence', 'ended'), 1)
  assert.equal(step(paths, 'c', 'sequence', 'ended'), -1)
  assert.equal(step(paths, 'c', 'repeat', 'ended'), 0)
  assert.equal(step(paths, 'b', 'single', 'ended'), 1)
  assert.equal(step(paths, 'b', 'single', 'next'), 2)
  assert.equal(step(paths, 'a', 'single', 'previous'), 2)
  assert.equal(step(paths, 'missing', 'shuffle', 'next'), -1)
  assert.equal(step([], '', 'repeat', 'next'), -1)
})
test('随机播放一轮不重复，上一首按播放历史返回，略过已移除条目', () => {
  const step = createPlayOrder(() => 0)
  const paths = ['a', 'b', 'c', 'd']
  const pick = (path, action = 'ended') => paths[step(paths, path, 'shuffle', action)]
  const b = pick('a'), c = pick(b), d = pick(c)
  assert.equal(new Set(['a', b, c, d]).size, 4)
  assert.equal(pick(d, 'previous'), c)
  assert.equal(pick(c, 'next'), d)
  paths.splice(paths.indexOf(c), 1)
  assert.equal(pick(d, 'previous'), b)
  assert.equal(step(['a'], 'a', 'shuffle', 'ended'), 0)
})
test('专辑原色忽略透明像素和黑白区域，无封面时使用暖色', () => {
  assert.equal(coverHue([]), 28)
  assert.equal(coverHue([0, 0, 0, 255, 245, 246, 247, 255]), 28)
  assert.equal(coverHue([255, 0, 0, 0, 0, 192, 0, 255]), 120)
  assert.equal(coverHue([0, 0, 255, 255, 255, 0, 0, 255, 0, 0, 200, 255]), 240)
})
test('设置保留静音，无法识别的选项回退至默认值', () => {
  const settings = { volume: 0, motion: false, lowPower: true, theme: 'oled', order: 'repeat', visualizer: 'wave' }
  assert.deepEqual(musicPreferences(settings), settings)
  assert.deepEqual(musicPreferences({ theme: 'missing', order: 'toString', lowPower: 'false', volume: NaN }),
    musicPreferences(null))
  assert.equal(musicPreferences({ volume: 2 }).volume, 1)
})
