import test from 'node:test'
import assert from 'node:assert/strict'
import { existsSync } from 'node:fs'
import { albumStyle, sceneFor, scenes } from '../../src/learning/appearance.js'
import { bytes, clock, videoLibrarySize } from '../../src/learning/media-format.js'

test('首页主题使用本地插画，新用户或无效选项回到流光主题', () => {
  assert.equal(sceneFor(null).id, 'pulse')
  assert.equal(sceneFor('unknown').id, 'pulse')
  assert.equal(new Set(scenes.map(item => item.id)).size, 4)
  for (const scene of scenes) {
    assert.equal(sceneFor(scene.id), scene)
    assert.equal(new URL(scene.image).protocol, 'file:')
    assert.ok(existsSync(new URL(scene.image)))
  }
})

test('封面零度色相有效，关闭取色、切到纯黑或封面缺失时恢复原配色', () => {
  const player = { thumbnail: 'art', hue: 0 }
  assert.deepEqual(albumStyle(true, 'vinyl', player), { '--album-hue': 0 })
  assert.equal(albumStyle(false, 'vinyl', player), null)
  assert.equal(albumStyle(true, 'oled', player), null)
  assert.equal(albumStyle(true, 'vinyl', { hue: 120 }), null)
  assert.equal(albumStyle(true, 'vinyl', { ...player, hue: NaN }), null)
  assert.equal(albumStyle(true, 'vinyl', null), null)
})

test('首页和视频库共用进度格式及存储占用单位', () => {
  assert.equal(clock(3781.4), '1:03:01')
  assert.equal(clock(7), '00:07')
  assert.equal(clock(-1), '00:00')
  assert.equal(clock(undefined), '00:00')
  assert.equal(bytes(0), '0 B')
  assert.equal(videoLibrarySize([{ bytes: 1024 ** 2 }, {}, { bytes: 1024 ** 2 / 2 }]), '1.5 MiB')
})
