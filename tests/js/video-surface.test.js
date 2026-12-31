import test from 'node:test'
import assert from 'node:assert/strict'
import { videoViewport, connectSurface } from '../../src/learning/video-surface.js'
import { NativeVideo } from '../../src/learning/native-video.js'
import { playbackPreferences } from '../../src/learning/playback-options.js'

const rect = {left:10,top:32,right:970,bottom:572,width:960,height:540}
test('原生视图按物理像素对齐，兼容 Retina、分数缩放和隐藏', () => {
  assert.deepEqual(videoViewport(rect,2,false),{visible:true,x:20,y:64,width:1920,height:1080})
  assert.equal(videoViewport(rect,1.25,false).width,1200)
  assert.equal(videoViewport(rect,1,true).visible,false)
  assert.equal(videoViewport({...rect,height:0},1,false).visible,false)
})

test('两种原生输出均不索取像素，兼容画布开关可持久化', async () => {
  assert.equal(playbackPreferences({}).nativeOutput,true)
  assert.equal(playbackPreferences({nativeOutput:false}).nativeOutput,false)
  for (const output of ['cocoa','d3d11']) {
    const calls = []
    const player = new NativeVideo('local',{}, {id:'test',output},assert.fail,async (cmd,data) => {
      calls.push([cmd,data.action?.type])
    })
    await player.draw(true)
    assert.equal(player.readyState,4)
    await player.surfaceCommand('viewport',videoViewport(rect,2,false))
    player.close()
    assert.deepEqual(calls,[['mpv_control','viewport'],['mpv_close',undefined]])
  }
})

test('窗口连续变化只发最新坐标，锁定后忽略未完成的显示请求', async t => {
  const original = globalThis.ResizeObserver
  t.after(() => { globalThis.ResizeObserver = original })
  globalThis.ResizeObserver = class { observe() {} disconnect() {} }
  let callback, resolve, exposed = false, current = rect
  const frames = []
  const win = Object.assign(new EventTarget(), {
    devicePixelRatio:2,
    requestAnimationFrame(fn) { callback=fn; return 1 },
    cancelAnimationFrame() { callback=null }
  })
  const doc = Object.assign(new EventTarget(), {defaultView:win,documentElement:{
    setAttribute() { exposed = true }, removeAttribute() { exposed = false }
  }})
  const shell = {style:{ setProperty(){},removeProperty(){} }}
  const box = { closest:sel => sel === '.shell' ? shell : null,
    getBoundingClientRect:()=>current,getClientRects:()=>[current] }
  const surface = connectSurface({ownerDocument:doc,parentElement:box},(_,area) => {
    frames.push(area)
    return new Promise(done => { resolve = done })
  },assert.fail)
  const opening = callback()
  current = {...rect,right:700}
  surface.schedule()
  await callback()
  current = {...rect,right:500}
  assert.equal(frames.length,1)
  resolve()
  await opening
  assert.equal(exposed,true)
  const pending = callback()
  assert.equal(frames[1].width,980)
  surface.close()
  resolve()
  await pending
  assert.equal(exposed,false)
  assert.equal(callback,null)
})
