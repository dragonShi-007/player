import test from 'node:test'
import assert from 'node:assert/strict'
import { chapterList, sourceStats, pictureFilter, neutral } from '../../src/learning/video-tools.js'

test('视频工具默认原画，调节不涉及转码', () => {
  assert.equal(pictureFilter(neutral,'id'), 'none')
  assert.match(pictureFilter({...neutral, sharpness:10},'id'), /url\(#id\)/)
  assert.equal(sourceStats({codec:'h264',frameRate:'30000/1001',bitRate:'1250000'}), 'H264 · 29.97 fps · 1.25 Mbps')
  assert.equal(sourceStats({frameRate:'0/0'}), '')
})
test('片头与片尾只提供章节入口，过滤错误的时间', () => {
  assert.deepEqual(chapterList([{title:' OP ',start:0},{start:-1},{start:42},{start:60}],60),
    [{title:'OP',start:0},{title:'章节 2',start:42}])
})
