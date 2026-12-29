import test from 'node:test'
import assert from 'node:assert/strict'
import { profileSnapshot, restorePreferences } from '../../src/learning/library-backup.js'
import { collectionKey } from '../../src/learning/music-collection.js'
import { correctionKey, correction } from '../../src/learning/corrections.js'

const positions = 'playback-positions-v1'
const key = correctionKey({ kind: 'audio', source: '/song.wav' }, null, true)
const line = text => correction({ start: 2, text: 'hello', zh: '你好', en: 'hello' }, 'en', text, '您好')
const record = (song, time, content) => ({
  [collectionKey]: [{ name: '夜曲', paths: [song] }],
  [positions]: [{ id: 'test', time }],
  [key]: { 0: line(content) },
  'caption-track:v': null,
  'music-lyric-delay:/song.wav': 0.3
})
function makeStorage(values) {
  const data = new Map(Object.entries(values).map(([k, v]) => [k, JSON.stringify(v)]))
  return {
    get length() { return data.size },
    key: i => [...data.keys()][i],
    getItem: k => data.get(k) ?? null,
    setItem: (k, v) => data.set(k, v),
    removeItem: k => data.delete(k)
  }
}

test('备份只包含媒体记录，保留逐句编辑和歌词偏移，排除模型配置及任务队列', () => {
  const saved = record('a', 1, 'Hi')
  saved[key][0].timing = { start: 2.1, end: 3.25, originalEnd: 3 }
  const store = makeStorage({ ...saved, translationModel: 'model', 'background-ai-v1': [{ path: '/db' }] })
  assert.deepEqual({ ...profileSnapshot(store) }, saved)
  const empty = makeStorage({})
  const changes = restorePreferences(profileSnapshot(store), false, empty)
  assert.deepEqual({ ...profileSnapshot(empty) }, saved)
  changes.rollback()
  assert.equal(empty.length, 0)
})

test('恢复时合并歌单、播放历史和不同句的编辑，只有显式选择覆盖才替换冲突', () => {
  const saved = record('a', 1, 'Hi')
  saved[key][2] = line('Welcome')
  saved[positions].push({ id: 'second', time: 15 })
  const store = makeStorage(record('b', 10, 'Hello'))
  restorePreferences(saved, false, store)
  const merged = profileSnapshot(store)
  assert.deepEqual(merged[collectionKey][0].paths, ['b', 'a'])
  assert.deepEqual(merged[positions].map(p => p.time), [10, 15])
  assert.equal(merged[key][0].text, 'Hello')
  assert.equal(merged[key][2].text, 'Welcome')
  restorePreferences(saved, true, store)
  assert.deepEqual({ ...profileSnapshot(store) }, saved)
})

test('拒绝无效和越权字段，空间不足时撤销已写入的记录', () => {
  const original = record('a', 1, 'Hi')
  const store = makeStorage(original)
  const saved = record('b', 20, 'Hello')
  for (const bad of [{ 'serial-models': false }, { [key]: { 1: {} } }, { [positions]: [{ id: 'x', time: -1 }] },
    { 'music-lyric-delay:abc': 120 }, { [collectionKey]: [{ name: 'x', paths: [1] }] }]) {
    assert.throws(() => restorePreferences({ ...saved, ...bad }, true, store))
  }
  const set = store.setItem
  store.setItem = (k, v) => { if (k === positions) throw Error('Quota exceeded'); set(k, v) }
  assert.throws(() => restorePreferences(saved, true, store), /空间不足/)
  assert.deepEqual({ ...profileSnapshot(store) }, original)
})
