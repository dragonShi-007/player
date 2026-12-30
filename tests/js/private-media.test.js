import test from 'node:test'
import assert from 'node:assert/strict'
import { preparePrivateVideo, validateAttachments, privateRecords, restorePrivateRecords, privateCaptions } from '../../src/learning/private-media.js'
import { captionLinesAt } from '../../src/learning/subtitle-file.js'
import { correctionKey } from '../../src/learning/corrections.js'
import { profileSnapshot } from '../../src/learning/library-backup.js'

test('移入前先收集该片校对，完成后公开记录和备份不再包含它，保留其他视频', () => {
  const item = { id:'film', positionKey:'opaque1' }
  const key = correctionKey({ kind:'video', entry:item }, 0, true)
  const other = correctionKey({ kind:'video', entry:{ id:'other' } }, 0, true)
  const rows = [{ id:'opaque1', time:12 }, { id:'opaque2', time:3 }]
  const patches = { 0: { start:1, before:'First line', text:'Private line', zh:'校对', keepTranslation:false,
    timing:{ start:2, end:3, originalEnd:3 } } }
  const db = new Map([['playback-positions-v1', JSON.stringify(rows)], ['caption-track:film','null'],
    [key, JSON.stringify(patches)], [other,'{}'], ['serial-models','true']])
  const storage = { get length() { return db.size }, key:i=>[...db.keys()][i], getItem:k=>db.get(k),
    removeItem:k=>db.delete(k), setItem:(k,v)=>db.set(k,v) }
  const { edits, forget } = privateRecords(item, storage)
  assert.ok(db.has(key))
  assert.equal(edits.position,12)
  const choices=privateCaptions({ edits, 'subtitles-0.jsonl':{language:'en',segments:[
    { start:1,end:3,text:'First line',en:'First line',zh:'原译文' }] } }, 0)
  assert.deepEqual(captionLinesAt(choices[0].data,1.7),[])
  assert.deepEqual(captionLinesAt(choices[0].data,2.5),['Private line','校对'])
  forget()
  assert.equal(db.has(key),false)
  assert.equal(db.has('caption-track:film'),false)
  assert.equal(db.has(other),true)
  assert.equal(db.has('serial-models'),true)
  assert.deepEqual(JSON.parse(db.get('playback-positions-v1')),rows.slice(1))
  assert.doesNotMatch(JSON.stringify(profileSnapshot(storage)),/Private line|opaque1/)
})
test('隐私字幕保留导入和识别两套版本，错误轨道不会阻止播放', () => {
  const doc = text => ({language:'zh', segments:[{start:1,end:2,text,en:'',zh:text}]})
  const choices = privateCaptions({ 'subtitles-1.jsonl':doc('识别'), 'subtitles-1.imported.jsonl':doc('导入'),
    'subtitles-1.choice.json':true, 'embedded.json':{tracks:[{}]} },1)
  assert.deepEqual(captionLinesAt(choices[0].data,1.5),['导入'])
  assert.deepEqual(captionLinesAt(choices[1].data,1.5),['识别'])
  assert.deepEqual(captionLinesAt(undefined,1.5),[])
})

function staging(options = {}) {
  const calls = [], discarded = []
  const run = () => preparePrivateVideo({
    async stage(...args) { calls.push(args); return 'original' },
    playable:async () => true, locked:() => false,
    discard:async route => discarded.push(route),
    ...options
  })
  return { calls, discarded, run }
}

test('普通库文件只加密一次，试播通过后返回同一份密文', async () => {
  const direct = staging({ playable:async route => route === 'original' })
  assert.equal(await direct.run(), 'original')
  assert.deepEqual(direct.calls, [[]])
  assert.deepEqual(direct.discarded, [])
})

test('试播失败、超时或读取异常只清理暂存文件，不重试或转码', async () => {
  for (const playable of [async () => false, async () => { throw Error('读取异常') }]) {
    const failed = staging({ playable })
    await assert.rejects(failed.run, /普通库原件已保留|读取异常/)
    assert.deepEqual(failed.calls, [[]])
    assert.deepEqual(failed.discarded, ['original'])
  }
})

test('加密期间锁定后不再试播或发布', async () => {
  let locked = false
  const pending = staging({ locked:() => locked, stage:async () => { locked = true; return 'original' },
    playable:async () => assert.fail('已锁定') })
  assert.equal(await pending.run(), null)
  assert.deepEqual(pending.discarded, [])
})

test('锁定时不重试也不发布，读写错误不触发转码', async () => {
  let locked = false
  const closed = staging({ locked:() => locked, playable:async () => { locked = true; return false } })
  assert.equal(await closed.run(), null)
  assert.equal(closed.calls.length, 1)
  let count = 0
  const failed = staging({ stage:async () => { count++; throw Error('磁盘空间不足') } })
  await assert.rejects(failed.run, /空间不足/)
  assert.equal(count, 1)
})

test('外挂双语、补加字幕和转码保留的内封字幕均能从私密记录显示', () => {
  const text = '1\n00:00:00,000 --> 00:00:02,000\nPrivate line\n私密译文'
  const records = {
    external:[{name:'demo.zh.srt', text}],
    added:[{name:'补加.vtt', text:'WEBVTT\n\n00:00.100 --> 00:02.000\n补加内容'}],
    'internal-0':{name:'内封字幕 1', text:text.replace('私密译文','内封译文')}
  }
  assert.equal(validateAttachments({id:'verified',tracks:[text]},1),'verified')
  const choices = privateCaptions(records, 0)
  assert.deepEqual(choices.map(c => c.name), ['demo.zh.srt','补加.vtt','内封字幕 1'])
  assert.deepEqual(captionLinesAt(choices[0].data,1),['Private line','私密译文'])
  assert.deepEqual(captionLinesAt(choices[1].data,1),['补加内容'])
  assert.deepEqual(captionLinesAt(choices[2].data,1),['Private line','内封译文'])
})

test('移入前逐一验证字幕，失败时不在错误消息中泄露字幕内容', () => {
  const text = '1\n00:00:00,000 --> 00:00:02,000\nValid'
  for (const tracks of [[text], [text, 'Private --> text'], [text,'{}']]) {
    assert.throws(()=>validateAttachments({id:'batch',tracks},2), e =>
      e.message.includes('原文件已保留') && !e.message.includes('Private'))
  }
})

test('移出后按新视频 ID 恢复字幕选择和校对，附加轨道可再次移入', () => {
  const values = new Map()
  const patch = { 0:{start:1,before:'hello',text:'Hello',zh:'你好'} }
  const edits = { caption:1000000, patches:{ '[1,"ai"]':patch } }
  restorePrivateRecords({id:'new'}, edits, {setItem:(k,v)=>values.set(k,v)})
  assert.equal(values.get('caption-track:new'),'1000000')
  assert.deepEqual(JSON.parse(values.get(correctionKey({kind:'video',entry:{id:'new'}},1,true))),patch)
  const choices = privateCaptions({
    edits, 'companions.json':[{name:'旧字幕',text:'1\n00:00:01,000 --> 00:00:03,000\n已保留'}],
    'subtitles-1.jsonl':{language:'en',segments:[{start:1,end:3,text:'hello',en:'hello',zh:'旧译文'}]}
  },0)
  assert.equal(choices.length,2)
  assert.deepEqual(captionLinesAt(choices[0].data,2),['已保留'])
  assert.deepEqual(captionLinesAt(choices[1].data,2),['Hello','你好'])
})
