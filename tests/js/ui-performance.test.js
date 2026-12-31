import test from 'node:test'
import assert from 'node:assert/strict'
import { virtualRange } from '../../src/learning/virtual-range.js'
import { posterQueue } from '../../src/learning/video-posters.js'
import { NativeVideo } from '../../src/learning/native-video.js'

test('视频网格和歌曲列表只挂载邻近行，缩放和尾部不足整行保持总高度', () => {
  for (const cols of [1,3,5,7]) {
    for (const offset of [-400,0,4000,80000]) {
      const {start,end,top,bottom} = virtualRange(501,cols,100,offset,500,2)
      assert.equal(start % cols,0)
      assert.ok(end-start <= cols*9)
      assert.equal(top + Math.ceil((end-start)/cols)*100 + bottom,Math.ceil(501/cols)*100)
      if (offset > 50100) assert.equal(end,501)
    }
  }
})

test('封面按最近使用淘汰，超出字节上限不常驻', async () => {
  const reads = []
  const queue = posterQueue(async id => { reads.push(id); return id },10,4)
  for (const id of ['a','b','a','c','b','large','large']) {
    await new Promise(resolve => queue.request({id},resolve))
  }
  assert.deepEqual(reads,['a','b','c','b','large','large'])
})

test('连续拖动仅发送最新的未执行定位', async () => {
  const calls = []
  const player = new NativeVideo('src',{}, {duration:100},assert.fail,async (_, {action}) => {
    calls.push(action.value)
    return {time:action.value}
  })
  for (let i=1; i<=90; i++) player.currentTime = i
  await player.pending
  assert.deepEqual(calls,[90])
})
