import { test } from 'node:test'
import assert from 'node:assert/strict'
import { parseMusicLyrics } from '../../src/learning/music-lyrics.js'
import { timedIndex } from '../../src/learning/video-transcript.js'
import { displayLyricIndex, karaokeParts, lyricTime, limitOffset, sungPercent, validMode } from '../../src/learning/karaoke.js'

test('增强 LRC 读取原文时间，支持偏移、同时间翻译、重复行与末尾时间', () => {
  const { segments } = parseMusicLyrics('[offset:500]\n[00:01]第一行\n[00:01][00:04]<00:01>First <00:02.25>line<00:02.50>\n[00:07]Plain', 'lrc', 10)
  assert.equal(segments[0].text, 'First line')
  assert.equal(segments[0].zh, '第一行')
  assert.deepEqual(segments[0].words, [
    { text: 'First', start: 1.5, end: 2.75 }, { text: 'line', start: 2.75, end: 3 }
  ])
  assert.equal(segments[1].words[0].start, 4.5)
  assert.deepEqual(karaokeParts(segments[0], '第一行', 'en'), [])
  assert.deepEqual(karaokeParts(segments[2], 'Plain', 'en'), [])
})

test('无结束标记时止于下一句，时间重叠或倒序不会跨行', () => {
  const { segments } = parseMusicLyrics('[00:00]<00:00>zero <00:01>one\n[00:02]<00:02>two<00:07>\n[00:03]<00:04>test<00:03>', 'lrc', 5)
  assert.equal(segments[0].words[1].end, 2)
  assert.equal(segments[1].words[0].end, 3)
  assert.deepEqual(segments[2].words, [])
})

test('中文多字词内均分时间，保留空格和标点，日韩按原时间轴', () => {
  const row = { text: '今天， 12', language: 'zh', words: [
    { text: '今天，', start: 1, end: 3 }, { text: '12', start: 3, end: 4 }
  ] }
  const parts = karaokeParts(row, row.text, 'mixed')
  assert.equal(parts.map(p => p.text).join(''), row.text)
  assert.equal(parts[1].start, 2)
  assert.equal(sungPercent(parts[1], 2.25), 25)
  assert.equal(sungPercent(parts[1], 0), 0)
  assert.equal(sungPercent(parts[1], 5), 100)
  for (const language of ['ko', 'ja']) {
    assert.equal(karaokeParts({ ...row, language }, row.text, 'mixed')[0].end, 3)
  }
})

test('暂停不插值，拖动重新锚定，缓冲时不无限外推，正偏移表示延后', () => {
  assert.equal(lyricTime(20, 220, true, 0), 20.22)
  assert.equal(lyricTime(20, 900, false, 0.5), 19.5)
  assert.equal(lyricTime(2, 0, true, -0.5), 2.5)
  assert.equal(lyricTime(2, 9000, true, 0), 2.35)
  assert.equal(limitOffset(0.3 - 0.1), 0.2)
  assert.equal(limitOffset(35), 30)
  assert.equal(limitOffset(null), 0)
  assert.equal(validMode('invalid'), 'ktv')
})

test('桌面歌词前奏预览第一句，间奏原位保持，下一句开始才换行，回拖不沿用旧索引', () => {
  const rows = [{ start: 1, end: 3 }, { start: 5, end: 6 }, { start: 40, end: 45 }]
  assert.equal(displayLyricIndex([], 0), -1)
  assert.equal(displayLyricIndex(rows, NaN), -1)
  assert.equal(displayLyricIndex(rows, -0.5), 0)
  assert.equal(displayLyricIndex(rows, 3), 0)
  assert.equal(displayLyricIndex(rows, 4.999), 0)
  assert.equal(displayLyricIndex(rows, 5), 1)
  assert.equal(displayLyricIndex(rows, 39.9), 1)
  assert.equal(displayLyricIndex(rows, 48), 2)
  assert.equal(displayLyricIndex(rows, 2), 0)
  assert.equal(timedIndex(rows, 4), -1)
  assert.equal(timedIndex(rows, 48), -1)
})
