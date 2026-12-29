import test from 'node:test'
import assert from 'node:assert/strict'
import { groupsFor, editList } from '../../src/learning/music-collection.js'
import { correctionKey, revise, applyCorrections } from '../../src/learning/corrections.js'
import { normalizeTranscript } from '../../src/learning/video-transcript.js'
import { exportSrt } from '../../src/learning/subtitle-file.js'

test('自建歌单去重、排序、重命名、删除时保持库和离线引用', () => {
  const tracks = [{path:'one'}, {path:'two'}]
  let lists = editList([], '', 'create', '清晨')
  for (const path of ['one','missing','two','two']) lists = editList(lists,'清晨','add',path)
  assert.throws(() => editList(lists, '', 'create', ' 清晨 '))
  lists = editList(lists, '清晨','rename','晚上')
  lists = editList(lists,'晚上','up','two')
  lists = editList(lists,'晚上','up','two')
  assert.deepEqual(groupsFor(tracks,'lists',lists)[0].tracks, [tracks[1],tracks[0]])
  assert.deepEqual(lists[0].paths, ['two','one','missing'])
  assert.equal(editList(lists, '晚上','delete').length,0)
  assert.equal(tracks.length,2)
})
test('同名专辑按专辑歌手区分，曲目按碟号及序号排序', () => {
  const tracks = [{artist:'甲',album:'录音',number:2},{artist:'乙',albumArtist:'甲',album:'录音',number:1},{artist:'丙',album:'录音'},{}]
  const albums=groupsFor(tracks,'album',[])
  assert.equal(albums.length,3)
  assert.equal(albums.find(g=>g.detail==='甲').tracks[0].artist,'乙')
  assert.equal(groupsFor(tracks,'artist',[]).length,4)
})
test('按音轨及来源保存手动修改，支持还原，不污染替换的字幕和时间戳', () => {
  const media={kind:'video',entry:{id:'id'}}
  const key=correctionKey(media,0,true)
  assert.notEqual(key,correctionKey(media,1,true))
  assert.notEqual(key,correctionKey(media,0,false))
  const db=new Map(), storage={getItem:k=>db.get(k),setItem:(k,v)=>db.set(k,v),removeItem:k=>db.delete(k)}
  const row={text:'Test',en:'Test',zh:'',start:0,end:2,translationStatus:'pending',words:[{text:'Test',start:0,end:1}]}
  const input=normalizeTranscript({version:3,language:'en',partial:true,segments:[row]})
  const edited=revise(input,0,key,{text:'Updated',zh:'校对'},storage)
  assert.equal(edited.partial,false)
  assert.equal(edited.segments[0].words.length,0)
  assert.equal(input.segments[0].words.length,1)
  assert.match(exportSrt(applyCorrections(input,JSON.parse(db.get(key)))),/Updated\n校对/)
  const changed=normalizeTranscript({...input,segments:[{...row,text:'Other'}]})
  assert.equal(applyCorrections(changed,JSON.parse(db.get(key))),changed)
  assert.deepEqual(revise(edited,0,key,null,storage),input)
})
test('逐句校时同步缩放词级时间，拒绝重叠，重开、导出和恢复原句保留精度', () => {
  const db = new Map()
  const storage = { getItem: k => db.get(k), setItem: (k,v) => db.set(k,v), removeItem: k => db.delete(k) }
  const key = correctionKey({ kind:'audio', source:'a.wav' }, null, true)
  const first = { text:'测试', en:'', zh:'测试', start:0, end:2, words:[{ text:'测', start:0, end:1 }] }
  const input = normalizeTranscript({ language:'zh', segments:[first, { ...first, start:3, end:4, words:[] }] })
  const save = (data, start, end) => revise(data, 0, key, { text:'测试', zh:'测试', start, end }, storage)
  assert.throws(() => save(input, 0, 3.1), /重叠/)
  assert.throws(() => save(input, 1, 1), /晚于/)
  assert.throws(() => save(input, 1, 1.0001), /晚于/)
  const updated = save(input, 1, 2)
  const reopened = applyCorrections(input, JSON.parse(db.get(key)))
  assert.equal(reopened.segments[0].words[0].end, 1.5)
  assert.equal(updated.segments[0].words[0].start, 1)
  assert.match(exportSrt(reopened), /00:00:01,000 --> 00:00:02,000/)
  const earlier = revise(updated, 1, key, { text:'尾句', zh:'', start:2, end:3 }, storage)
  assert.throws(() => save(earlier, 0, 2.5), /重叠/)
  assert.deepEqual(revise(revise(earlier, 1, key, null, storage), 0, key, null, storage), input)
  assert.equal(db.size, 0)
})

test('重新导入字幕后相邻句时间变动时保留校字，停用冲突的时间调整', () => {
  const first = { text:'原句', en:'', zh:'原句', start:0, end:1 }
  const updated = normalizeTranscript({ language:'zh', segments:[first, { ...first, start:1.5, end:3 }] })
  const result = applyCorrections(updated, {0:{start:0, before:'原句', text:'校正', zh:'校正',
    timing:{ originalEnd:1, start:0, end:2 }}})
  assert.equal(result.segments[0].text, '校正')
  assert.equal(result.segments[0].end, 1)
})
