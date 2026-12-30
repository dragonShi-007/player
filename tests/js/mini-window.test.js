import test from 'node:test'
import assert from 'node:assert/strict'
import { miniBounds, miniVisibility } from '../../src/learning/mini-window.js'

test('旧设置只恢复位置，迷你窗按屏幕缩放固定大小并限制到工作区', () => {
  const monitor = { name:'外接屏', scaleFactor:2, position:{x:-2560,y:0}, size:{width:2560,height:1440} }
  const old = { x:-300, y:1380, width:990, height:540 }
  assert.deepEqual(miniBounds(old, [monitor], monitor), {x:-828,y:1128,width:828,height:312})
  assert.equal(miniBounds(null, [], null), null)
})

test('切换歌曲期间只隐藏一次主窗口，返回时显示、还原并聚焦', async () => {
  const calls = []
  const win = { hide:()=>calls.push('hide'), show:()=>calls.push('show'),
    unminimize:()=>calls.push('restore'), setFocus:()=>calls.push('focus') }
  const state = miniVisibility(win, assert.fail)
  await state.setMini(false)
  assert.deepEqual(calls, [])
  await state.setMini(true)
  await state.setMini(true)
  assert.equal(state.hidden(), true)
  await state.setMini(false)
  await state.setMini(false)
  assert.equal(state.hidden(), false)
  assert.deepEqual(calls, ['hide','show','restore','focus'])
})

test('主窗口正在隐藏时关闭小窗也会还原，隐藏失败不会误判为已隐藏', async () => {
  let finish, visible = true
  const win = {
    hide:()=>new Promise(resolve => { finish = () => { visible=false; resolve() } }),
    show:()=>{ visible=true }, unminimize:()=>{}, setFocus:()=>{}
  }
  const errors = []
  const state = miniVisibility(win, e=>errors.push(e.message))
  const hiding = state.setMini(true)
  await Promise.resolve()
  const showing = state.setMini(false)
  finish()
  await Promise.all([hiding,showing])
  assert.equal(visible,true)
  win.hide = () => { throw Error('failed') }
  await state.setMini(true)
  assert.equal(state.hidden(),false)
  assert.deepEqual(errors,['failed'])
})

test('主窗口首次恢复失败时保留小窗，允许再次返回', async () => {
  const errors = []
  const win = { hide() {}, show() { throw Error('failed') }, unminimize() {}, setFocus() {} }
  const state = miniVisibility(win, e => errors.push(e.message))
  await state.setMini(true)
  assert.equal(await state.setMini(false), false)
  assert.deepEqual(errors, ['failed'])
  win.show = () => {}
  assert.equal(await state.setMini(false), true)
})
