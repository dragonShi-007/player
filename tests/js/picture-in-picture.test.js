import test from 'node:test'
import assert from 'node:assert/strict'
import { pipBounds, floatPlayer } from '../../src/learning/picture-in-picture.js'

const screen = { scaleFactor: 2, workArea: {
  position: { x: -2880, y: 40 }, size: { width: 2880, height: 1650 }
} }

test('画中画在当前屏幕可用区右下角，兼容负坐标、高分屏与竖屏', () => {
  assert.deepEqual(pipBounds(screen, 16 / 9), { x: -996, y: 1006, width: 960, height: 648 })
  const vertical = pipBounds(screen, 9 / 16)
  assert.ok(vertical.width < vertical.height)
  assert.ok(vertical.y >= 40 && vertical.y + vertical.height < 1690)
})

function mockWindow(fail) {
  const original = { width: 1420, height: 800 }, pos = { x: -2080, y: 45 }
  const win = {
    isMaximized: () => true, isDecorated: () => true, isAlwaysOnTop: () => false,
    isResizable: () => true, isMaximizable: () => true,
    setResizable(value) { this.resizable = value },
    setMaximizable(value) { this.maximizable = value },
    innerSize: () => original, outerPosition: () => pos,
    unmaximize() { this.maximized = false },
    maximize() { this.maximized = true },
    setAlwaysOnTop(value) { if (value && fail) throw Error('unsupported'); this.pinned = value },
    setDecorations(value) { this.decorated = value },
    setMinSize(size) { this.min = size },
    setSize(size) { this.size = size },
    setPosition(pos) { this.position = pos }
  }
  return { win, original, pos }
}

test('退出或置顶失败均恢复播放器位置、窗口边框、最小尺寸和最大化状态', async () => {
  for (const fail of [false, true]) {
    const { win, original, pos } = mockWindow(fail)
    if (fail) await assert.rejects(floatPlayer(win, screen, 16 / 9), /unsupported/)
    else {
      const restore = await floatPlayer(win, screen, 16 / 9)
      assert.equal(win.maximized, false)
      assert.equal(win.min.width, 320)
      assert.equal(win.resizable, false)
      assert.equal(win.maximizable, false)
      assert.equal(win.pinned, true)
      assert.equal(win.decorated, false)
      await restore()
    }
    assert.equal(win.resizable, true)
    assert.equal(win.maximizable, true)
    assert.equal(win.pinned, false)
    assert.equal(win.decorated, true)
    assert.equal(win.maximized, true)
    assert.equal(win.position, pos)
    assert.equal(win.size, original)
    assert.equal(win.min.width, 1040)
  }
})
