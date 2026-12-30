import test from 'node:test'
import assert from 'node:assert/strict'
import { preparePrivateVideo, validateAttachments, privateRecords, restorePrivateRecords, privateCaptions, privateLines } from '../../src/learning/private-media.js'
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
  assert.deepEqual(privateLines(choices[0],1.7),[])
  assert.deepEqual(privateLines(choices[0],2.5),['Private line','校对'])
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
  assert.deepEqual(privateLines(choices[0],1.5),['导入'])
  assert.deepEqual(privateLines(choices[1],1.5),['识别'])
  assert.deepEqual(privateLines(undefined,1.5),[])
})

function staging(options = {}) {
  const calls = [], discarded = []
  const run = () => preparePrivateVideo({
    async stage(args) { calls.push(args); return args.transcode ? 'mp4' : 'original' },
    playable:async () => true, locked:() => false,
    discard:async route => discarded.push(route),
    ...options
  })
  return { calls, discarded, run }
}

test('默认保留普通库的可播放文件，仅在明确指定转码时直接编码', async () => {
  const original = staging({ confirmTranscode:() => assert.fail('试播成功无需询问') })
  assert.equal(await original.run(), 'original')
  assert.deepEqual(original.calls, [{ transcode:false, retry:null }])
  const forced = staging({ transcode:true })
  assert.equal(await forced.run(), 'mp4')
  assert.deepEqual(forced.calls, [{ transcode:true, retry:null }])
})

test('试播失败或超时未获同意时只清理暂存文件，不自动转码', async () => {
  for (const confirmTranscode of [undefined, async () => false]) {
    const cancelled = staging({ playable:async () => false, confirmTranscode })
    assert.equal(await cancelled.run(), null)
    assert.deepEqual(cancelled.calls, [{ transcode:false, retry:null }])
    assert.deepEqual(cancelled.discarded, ['original'])
  }
})

test('同意转码后只对上一次的密文地址重试一次，仍失败就丢弃', async () => {
  const confirmTranscode = async () => true
  const retry = staging({ playable:async route => route === 'mp4', confirmTranscode })
  assert.equal(await retry.run(), 'mp4')
  assert.deepEqual(retry.calls, [{ transcode:false, retry:null }, { transcode:true, retry:'original' }])
  for (const transcode of [false, true]) {
    const failed = staging({ transcode, playable:async () => false, confirmTranscode })
    await assert.rejects(failed.run, /原文件已保留/)
    assert.equal(failed.calls.length, transcode ? 1 : 2)
    assert.deepEqual(failed.discarded, ['mp4'])
  }
})

test('转码确认期间锁定会撤销操作，即便稍后确认也不会继续', async () => {
  let locked = false
  const pending = staging({ locked:() => locked, playable:async () => false,
    confirmTranscode:async () => { locked = true; return true } })
  assert.equal(await pending.run(), null)
  assert.deepEqual(pending.calls, [{ transcode:false, retry:null }])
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
  assert.deepEqual(privateLines(choices[0],1),['Private line','私密译文'])
  assert.deepEqual(privateLines(choices[1],1),['补加内容'])
  assert.deepEqual(privateLines(choices[2],1),['Private line','内封译文'])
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
  assert.deepEqual(privateLines(choices[0],2),['已保留'])
  assert.deepEqual(privateLines(choices[1],2),['Hello','你好'])
})
