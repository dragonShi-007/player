import { test } from 'node:test'
import assert from 'node:assert/strict'
import { lyricBounds, lyricStyle } from '../../src/learning/lyric-window.js'

const screen = (name, x, scaleFactor) => ({
  name, scaleFactor, position: { x, y: 0 }, size: { width: 1920, height: 1080 },
  workArea: { position: { x, y: 32 }, size: { width: 1920, height: 1000 } }
})
test('桌面歌词记住副屏位置，按缩放比例恢复并避开任务栏', () => {
  const screens = [screen('main', 0, 1), screen('left', -1920, 2)]
  assert.deepEqual(lyricBounds({ x: -1700, y: 810, monitor: 'left', width: 660, height: 150 }, screens),
    { x: -1700, y: 732, width: 1320, height: 300 })
  assert.deepEqual(lyricBounds({ x: -1700, y: 900, width: 660, height: 150 }, [screens[0]]),
    { x: 0, y: 882, width: 660, height: 150 })
  assert.equal(lyricBounds(null, []), null)
})
test('歌词样式限制字号、透明度和字体，旧设置失效时保留默认值', () => {
  const style = lyricStyle({ color: 'none', size: 1000, opacity: -5, font: 'unknown', shadow: false })
  assert.deepEqual(style, { ...lyricStyle(null), size: 68, opacity: 0, shadow: false })
})
