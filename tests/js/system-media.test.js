import test from 'node:test'
import assert from 'node:assert/strict'
import { handleMediaCommand, updateBrowserSession } from '../../src/learning/system-media.js'

function session(kind = 'audio') {
  const events = []
  const target = { current: 2, duration: 30, playing: false,
    seek: time => events.push(time),
    toggle() { this.playing = !this.playing; events.push(this.playing) } }
  const send = (action, position, revision = 7) => handleMediaCommand({ revision, action, position },
    { kind, revision: 7 }, target, action => events.push(action))
  return { send, events, target }
}

test('系统播放和暂停幂等，切歌后忽略旧会话的控制事件', () => {
  const { send, events, target } = session()
  send('play')
  send('play')
  send('pause', null, 6)
  send('pause')
  send('pause')
  send('toggle')
  send('next')
  send('previous')
  target.loading = true
  send('next')
  assert.deepEqual(events, [true, false, true, 'next', 'previous'])
})
test('视频禁用切歌，系统定位限制在播放时长内，转码中不允许跳转', () => {
  const { send, events, target } = session('video')
  send('next')
  send('back')
  send('forward')
  send('seek', 13.25)
  send('seek', Infinity)
  send('seek', 60)
  target.conversion = {}
  send('seek', 15)
  assert.deepEqual(events, [0, 7, 13.25, 30])
})
test('浏览器会话切换视频时清理音乐按钮，关闭后释放全部处理函数', t => {
  globalThis.MediaMetadata = class { constructor(value) { Object.assign(this, value) } }
  t.after(() => { delete globalThis.MediaMetadata })
  const actions = {}, events = []
  const browser = { setActionHandler: (name, fn) => { actions[name] = fn }, setPositionState: p => { browser.position = p } }
  const state = { revision: 9, audio: true, metadata: { title: '声' }, playing: true, duration: 60, position: 24.3, rate: 1.5 }
  updateBrowserSession(browser, state, event => events.push(event))
  actions.nexttrack()
  actions.seekto({ seekTime: 3 })
  assert.deepEqual(events.map(e => [e.revision, e.action, e.position]), [[9, 'next', undefined], [9, 'seek', 3]])
  assert.equal(browser.position.playbackRate, 1.5)
  updateBrowserSession(browser, { ...state, audio: false, playing: false })
  assert.equal(actions.nexttrack, null)
  assert.equal(browser.playbackState, 'paused')
  updateBrowserSession(browser, null)
  assert.equal(browser.metadata, null)
  assert.ok(Object.values(actions).every(fn => !fn))
})

test('浏览器不支持封面或个别按键时，播放和停止仍然可用', t => {
  globalThis.MediaMetadata = class { constructor() { throw new TypeError('unsupported') } }
  t.after(() => { delete globalThis.MediaMetadata })
  const actions = {}, { target, events } = session()
  const browser = { metadata: { title: '旧曲' }, setActionHandler(name, fn) {
    if (name === 'pause') throw new Error('unsupported')
    actions[name] = fn
  } }
  const state = { revision: 7, audio: true, metadata: { title: '新曲' }, playing: false, duration: 30 }
  updateBrowserSession(browser, state, command => handleMediaCommand(command, { revision: 7, kind: 'audio' }, target))
  actions.play()
  actions.stop()
  actions.stop()
  assert.deepEqual(events, [true, false])
  assert.equal(browser.metadata, null)
})
