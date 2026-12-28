import { test } from 'node:test'
import assert from 'node:assert/strict'
import { fontOptions, lyricBounds, lyricFamily, lyricStyle } from '../../src/learning/lyric-window.js'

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

test('本机字体显示本地名称，过滤竖排、内部名称和重复项，保留中西文回退字体', () => {
  const options = fontOptions([
    { family: 'Songti SC', label: '宋体' }, { family: 'Songti SC' },
    { family: '@宋体' }, { family: '.Hidden' }, { family: ' ' }, null
  ])
  assert.deepEqual(options, [{ id: 'local:Songti SC', family: 'Songti SC', label: '宋体' }])
  assert.equal(lyricFamily(options[0].id), '"Songti SC", ' + lyricFamily('system'))
  assert.equal(lyricFamily('local:Example, Co.'), '"Example, Co.", ' + lyricFamily('system'))
  assert.deepEqual(fontOptions(null), [])
})

test('旧版字体设置可以继续使用，本机字族和字重、字距可恢复且限制范围', () => {
  for (const font of ['system', 'rounded', 'serif', 'mono', 'local:苹方']) {
    const prefs = lyricStyle({ font, weight: 500, spacing: 1.5 })
    assert.equal(prefs.font, font)
    assert.equal(prefs.weight, 500)
    assert.equal(prefs.spacing, 1.5)
  }
  assert.equal(lyricStyle({ font: 'local:' }).font, 'system')
  assert.equal(lyricStyle({ font: 'constructor' }).font, 'system')
  assert.equal(lyricStyle({ weight: 1250 }).weight, 600)
  assert.equal(lyricStyle({ spacing: 100 }).spacing, 5)
})
