import test from 'node:test'
import assert from 'node:assert/strict'
import { captionChoices, captionTranscript } from '../../src/learning/embedded-captions.js'
import { parseSubtitleFile, exportSrt } from '../../src/learning/subtitle-file.js'

const track = (index, language, texts, offset = 0) => ({
  index, language, cues: texts.map((text, i) => ({ text, start: i * 3 + offset, end: i * 3 + 2 + offset }))
})

test('同轨双语和纯中文不翻译，缺译外语按句标记', () => {
  for (const text of ['Hello\n你好', '你好\nHello', 'こんにちは\n你好', '안녕하세요\n你好', '你好']) {
    const [choice] = captionChoices([track(0, 'und', [text])])
    assert.equal(choice.data.partial, false)
    assert.equal(choice.data.segments[0].zh, '你好')
    assert.equal(captionTranscript(parseSubtitleFile(exportSrt(choice.data))).partial, false)
  }
  const [choice] = captionChoices([track(1, 'eng', ['Hello\n你好', 'Bye', '好'])])
  assert.deepEqual(choice.data.segments.map(row => row.translationStatus), ['translated', 'pending', 'translated'])
})

test('中外文分轨按时间匹配，不因漏句串行，保留单独轨道', () => {
  const zh = track(1, 'chi', ['第一', '第二', '第三'], 0.12)
  const en = track(0, 'eng', ['First', 'Second', 'Third'])
  const [full] = captionChoices([zh, en])
  assert.equal(full.data.partial, false)
  assert.equal(full.data.segments[0].text, 'First')
  zh.cues.splice(1, 1)
  const result = captionChoices([en, zh])
  assert.equal(result.length, 3)
  assert.deepEqual(result[0].data.segments.map(s => s.zh), ['第一', '', '第三'])
  assert.equal(result[0].data.partial, true)
  assert.equal(captionChoices([en, track(3, 'zho', ['过晚'], 100)]).length, 2)
})

test('有日文轨道标记的纯汉字短句按日语处理，不错误跳过', () => {
  const [source] = captionChoices([track(3, 'jpn', ['電車'])])
  assert.equal(source.data.language, 'ja')
  assert.equal(source.data.partial, true)
})
