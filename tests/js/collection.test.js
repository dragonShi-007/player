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
