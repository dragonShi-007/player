import test from 'node:test'
import assert from 'node:assert/strict'
import { captionLines, exportSrt, lyricLines, parseSubtitleFile } from '../../src/learning/subtitle-file.js'
import { VideoLearningView } from '../../src/learning/video-learning-view.js'
import { mediaDocument } from './video-dom.js'
import { parseMusicLyrics } from '../../src/learning/music-lyrics.js'

test('带 BOM 的双语 SRT 可切换语言并往返导出', () => {
  const transcript = parseSubtitleFile('\uFEFF1\r\n00:00:00,500 --> 00:00:01,100\r\n你好\r\n<i>Hello</i>\r\n\r\n2\r\n01:00:13,003 --> 01:01:22,123\r\nBye!')
  const [row] = transcript.segments
  assert.equal(row.start, 0.5)
  assert.deepEqual(captionLines(row, 'bilingual'), ['Hello', '你好'])
  assert.deepEqual(captionLines(row, 'zh'), ['你好'])
  assert.deepEqual(captionLines(row, 'off'), [])
  assert.deepEqual(parseSubtitleFile(exportSrt(transcript)), transcript)
})

test('WebVTT 保留纯文本，合并同时间的两条字幕，忽略注释与定位', () => {
  const file = 'WEBVTT\n\nNOTE 本地文件\n\ncue-a\n00:01.000 --> 00:02.05 align:start\n<v Name>A &amp; B</v>\n\n00:01.000 --> 00:02.050\n甲和乙'
  const { segments } = parseSubtitleFile(file)
  assert.equal(segments.length, 1)
  assert.deepEqual(captionLines(segments[0], 'bilingual'), ['A & B', '甲和乙'])
  assert.equal(segments[0].end, 2.05)
  assert.equal(parseSubtitleFile('00:01.000 --> 00:02.000\n早上好').language, 'zh')
})

test('LRC 歌词保留时间轴、偏移和中英文内容，并合并同时间行', () => {
  const transcript = parseMusicLyrics('[ar:Test]\n[offset:500]\n[00:01.20][00:02.5]Hello\n[00:02.50]Again\n[00:03.00]你好', 'lrc', 8)
  assert.equal(transcript.segments.length, 3)
  assert.equal(transcript.segments[0].start, 1.7)
  assert.equal(transcript.segments[0].end, 3)
  assert.deepEqual(captionLines(transcript.segments[0], 'bilingual'), ['Hello'])
  assert.equal(transcript.segments[1].text, 'Hello\nAgain')
  assert.deepEqual(captionLines(transcript.segments[2], 'bilingual'), ['你好'])
  assert.throws(() => parseMusicLyrics('[00:20.00]Too late', 'lrc', 10), /超出音频时长/)
  assert.throws(() => parseMusicLyrics('plain words without timestamps', 'lrc', 0))
})

test('LRC 同步双语分行，间隔小于 100 毫秒的两句不会重叠', () => {
  const { segments } = parseMusicLyrics('[00:01.00]First\r\n[00:01.00]第一句\r\n[00:01.05]Second', 'lrc', 3)
  assert.equal(segments[0].end, segments[1].start)
  assert.deepEqual(captionLines(segments[0], 'bilingual'), ['First', '第一句'])
  assert.deepEqual(captionLines(segments[0], 'zh'), ['第一句'])
})

test('日语视频字幕和歌词都显示原文与中文翻译，导出不引入英文', () => {
  const row = { start: 0, end: 1, text: 'テストです', en: 'Test', zh: '测试' }
  const transcript = { language: 'ja', segments: [row] }
  assert.deepEqual(lyricLines(undefined, 'ja'), [])
  assert.deepEqual(lyricLines(row, 'ja'), ['テストです', '测试'])
  assert.deepEqual(lyricLines({ ...row, zh: '', en: '' }, 'ja'), ['テストです'])
  assert.deepEqual(captionLines(row, 'original', 'ja'), ['テストです'])
  assert.deepEqual(captionLines(row, 'bilingual', 'ja'), ['テストです', '测试'])
  assert.match(exportSrt(transcript), /テストです\n测试/)
  assert.doesNotMatch(exportSrt(transcript), /Test/)
  const imported = parseMusicLyrics('[00:00]Hello\n[00:00]你好', 'lrc', 3)
  assert.deepEqual(lyricLines(imported.segments[0], imported.language), ['Hello', '你好'])
})

test('中文原文在字幕、歌词和导出中均只出现一次', () => {
  const row = { start: 0, end: 1, text: '这是原文。', zh: '这是原文。', en: '' }
  for (const language of ['zh', 'zh-Hant', 'yue']) {
    assert.deepEqual(captionLines(row, 'bilingual', language), [row.text])
    assert.deepEqual(lyricLines(row, language), [row.text])
    assert.equal(exportSrt({ language, segments: [row] }).match(/这是原文。/g).length, 1)
  }
})

test('本地 JSON 保留词级时间而不沿用工作进程状态，拒绝空文件、乱序时间和损坏的字幕', () => {
  const words = [{ text: 'Hi', start: 1, end: 2 }]
  const result = parseSubtitleFile(JSON.stringify({ language: 'en', processing: true, segments: [{ text: 'Hi', en: 'Hi', zh: '你好', start: 1, end: 2, words }] }))
  assert.deepEqual(result.segments[0].words, words)
  assert.equal(result.processing, false)
  for (const file of ['', '{', '{}', 'WEBVTT', '00:01,000 --> 00:00,000\nHi', '00:02,000 --> 00:03,000\nA\n\n00:01,000 --> 00:02,000\nB']) {
    assert.throws(() => parseSubtitleFile(file))
  }
})

test('打开本地单语字幕无需服务，不显示不存在的译文、解析或重试', async context => {
  const video = mediaDocument().createElement('video')
  const transcript = parseSubtitleFile('00:01,000 --> 00:02,000\n你好')
  const panel = new VideoLearningView({ video, service: { transcript: () => transcript } })
  context.after(() => panel.destroy())
  await new Promise(setImmediate)
  assert.equal(panel.rows[0].analysis.hidden, true)
  assert.equal(panel.retryButton.hidden, true)
  assert.doesNotMatch(panel.rows[0].dom.textContent, /等待翻译/)
  panel.rows[0].dom.childNodes[1].click()
  assert.equal(video.currentTime, 1)
  assert.equal(panel.activeRow, 0)
})

test('桌面学习区调用本地解析与重试服务，不访问旧版 HTTP 路由', async context => {
  const video = mediaDocument().createElement('video')
  const data = { version: 3, language: 'en', segments: [
    { start: 1, end: 2, text: 'Hi', en: 'Hi', zh: '', translationStatus: 'error' }
  ] }
  const panel = new VideoLearningView({ video, service: {
    transcript: () => parseSubtitleFile(JSON.stringify(data)),
    retry: async index => { data.segments[index].zh = '你好'; data.segments[index].translationStatus = 'translated' },
    analyze: async (index, language) => ({ model: 'local', language, lesson: { paragraphs: [`句子 ${index}：${language}`], examples: [] } })
  } })
  context.after(() => panel.destroy())
  await new Promise(setImmediate)
  assert.equal(panel.rows[0].analysis.disabled, true)
  await panel.retryTranslations(0)
  assert.match(panel.rows[0].dom.textContent, /你好/)
  assert.equal(panel.rows[0].analysis.disabled, false)
  await panel.toggleLesson(panel.rows[0])
  assert.match(panel.rows[0].detail.textContent, /句子 0：en/)
})
