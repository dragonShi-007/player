import test from 'node:test'
import assert from 'node:assert/strict'
import { playbackPreferences, loopPoints, handoff, captionStyle } from '../../src/learning/playback-options.js'

test('音效和字幕样式限制在有效范围', () => {
  const settings = playbackPreferences({ bands:[-90,110,'x'], font:'bad', opacity:-50, color:'bad', scale:300 })
  assert.deepEqual(settings.bands, [-12,12,0,0,0,0,0,0,0,0])
  assert.equal(captionStyle(settings)['--caption-background'], '#05050700')
  assert.equal(captionStyle(settings).color, '#ffffff')
  assert.equal(captionStyle(settings)['--caption-scale'],1.8)
})
test('衔接限制在曲尾，极短歌曲和普通模式不交叠', () => {
  const opts = playbackPreferences({ transition:'fade', seconds:3 })
  assert.equal(handoff(opts,30,24),null)
  assert.equal(handoff(opts,1,.9),null)
  assert.deepEqual(handoff(opts,30,27),{ wait:0,fadeMs:3000 })
  assert.equal(handoff(opts,30,29).fadeMs,1000)
  assert.equal(handoff({...opts,transition:'gapless'},30,29.9),null)
  assert.equal(handoff({...opts,transition:'off'},30,29.9),null)
})
test('区间循环可从零秒开始并拒绝逆序或过短区间', () => {
  assert.throws(()=>loopPoints([],3,'b'))
  assert.throws(()=>loopPoints([3],3.1,'b'))
  assert.deepEqual(loopPoints([0],3,'b'),[0,3])
  assert.deepEqual(loopPoints([0,3],2,'a'),[2])
  assert.deepEqual(loopPoints([0,3],2,'clear'),[])
})

test('无缝衔接由 libmpv 管理，曲尾不提前截断最后一段音频', () => {
  for (const current of [9.5,9.9,9.99,10]) {
    assert.equal(handoff({transition:'gapless'},10,current),null)
  }
})
