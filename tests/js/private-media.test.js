import test from 'node:test'
import assert from 'node:assert/strict'
import { privateRecords, privateCaptions, privateLines } from '../../src/learning/private-media.js'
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
