import assert from 'node:assert/strict'
import test from 'node:test'
import { appendRecognition, applyTranslation, normalizeTranscript, sourceLanguage, timedIndex, wordParts } from '../../src/learning/video-transcript.js'
import { VideoLearningView } from '../../src/learning/video-learning-view.js'
import { SubtitleWindow } from '../../src/learning/subtitle-window.js'
import { generateLesson, lessonContext, validateLesson } from '../../reference/video-learning.mjs'
import { jsonResponse, mediaDocument } from './video-dom.js'

const transcript = { version: 2, language: 'en', segments: [
  { start: 1, end: 3, text: 'We need help.', en: 'We need help.', zh: '我们需要帮助。', words: [
    { text: 'We', start: 1, end: 1.3 }, { text: 'need', start: 1.5, end: 2 }, { text: 'help.', start: 2.2, end: 3 }
  ] },
  { start: 5, end: 6, text: 'Thank you.', en: 'Thank you.', zh: '谢谢。', words: [{ text: 'Thank', start: 5, end: 5.4 }, { text: 'you.', start: 5.5, end: 6 }] }
] }
const lesson = { paragraphs: [
  'We need help. 是直接提出需要帮助。如果想说明具体需要别人帮什么，可以接 with this，或用 help with 加要处理的事情。',
  'need 在这里直接接名词 help。练习时先把 need help 连起来读，再加上 we，避免在两个词之间加元音；重音可落在 need 和 help 上。'
], examples: [{ en: 'Could you help me with this form?', zh: '你能帮我填一下这张表吗？' }] }

function previewTranscript(language) {
  return { ...normalizeTranscript({ language, version: 3, processing: true, segments: [] }), recognizing: true }
}

function recognition(language, id, text) {
  return { language, segment: { id, text, start: id, end: id + 1, words: [{ text, start: id, end: id + 1 }] } }
}

test('预览拒绝重复、乱序、跨语言和延迟事件，中文和粤语始终只有原文', () => {
  for (const language of ['zh', 'zh-Hant', 'yue', 'en', 'ja', 'ko']) {
    const data = previewTranscript(language)
    const first = recognition(language, 0, '原文')
    assert.ok(appendRecognition(data, first))
    assert.equal(appendRecognition(data, first), false)
    assert.equal(appendRecognition(data, recognition(language, 2, '乱序')), false)
    assert.equal(appendRecognition(data, recognition('fr', 1, '其他语言')), false)
    const overlap = recognition(language, 1, '重叠')
    overlap.segment.start = 0.9
    assert.equal(appendRecognition(data, overlap), false)
    assert.equal(applyTranslation(data, { id: 0, zh: '过早', translationStatus: 'translated' }), false)
    assert.equal(data.counts.total, 1)
    const chinese = sourceLanguage(language) === 'zh'
    assert.equal(data.counts.translated, Number(chinese))
    assert.equal(data.segments[0].zh, chinese ? '原文' : '')
    assert.equal(data.segments[0].en, language === 'en' ? '原文' : '')
    data.recognizing = false
    assert.equal(appendRecognition(data, recognition(language, 1, '过期')), false)
  }
})

test('混合语言逐句保留语种，中文只显示一次且不接受补译', async context => {
  const data = previewTranscript('mixed')
  for (const [id, language, text] of [[0, 'zh', '欢迎'], [1, 'en', 'Hello'], [2, 'ja', '今日は']]) {
    const event = recognition('mixed', id, text)
    event.segment.language = language
    assert.ok(appendRecognition(data, event))
  }
  assert.equal(data.counts.translated, 1)
  data.recognizing = false
  const update = id => applyTranslation(data, { id, zh: '你好', translationStatus: 'translated' })
  assert.equal(update(0), false)
  assert.ok(update(1) && update(2))
  const restored = normalizeTranscript(data)
  assert.deepEqual(restored.segments.map(row => row.language), ['zh', 'en', 'ja'])
  const panel = new VideoLearningView({ video: mediaDocument().createElement('video'), service: { transcript: () => restored } })
  context.after(() => panel.destroy())
  await new Promise(setImmediate)
  assert.equal(panel.rows[0].dom.textContent.split('欢迎').length, 2)
  assert.match(panel.rows[1].dom.textContent, /Hello你好/)
  assert.match(panel.rows[2].dom.textContent, /今日は你好/)
  assert.equal(panel.rows[2].dom.childNodes[1].getAttribute('lang'), 'ja')
})

test('原文逐句到达时保留跟随、高亮、搜索和测量高度，切换到翻译后沿用时间轴', async context => {
  const doc = mediaDocument()
  const video = doc.createElement('video')
  const data = previewTranscript('ja')
  appendRecognition(data, recognition('ja', 0, '最初'))
  const panel = new VideoLearningView({ video, service: { transcript: () => data } })
  context.after(() => panel.destroy())
  await new Promise(setImmediate)
  const first = panel.rows[0]
  assert.equal(panel.activeWord.textContent, '最初')
  panel.window.measure([[0, 155]], 0)
  panel.search.value = '最後'
  panel.search.dispatchEvent(new Event('input'))
  assert.equal(panel.counter.textContent, '无匹配')
  for (let id = 1; id <= 250; id++) {
    assert.ok(appendRecognition(data, recognition('ja', id, id === 250 ? '最後' : '途中')))
    panel.appendRows()
  }
  assert.equal(doc.defaultView.frames.size, 1)
  doc.defaultView.stepFrame()
  assert.equal(panel.counter.textContent, '1 / 1')
  assert.equal(panel.rows[0], first)
  assert.equal(panel.window.offsets[251], 155 + 250 * 104)
  assert.ok(panel.rowHost.childNodes.length < 40)
  video.currentTime = 250.5
  video.dispatchEvent(new Event('seeking'))
  assert.equal(panel.activeWord.textContent, '最後')
  assert.equal(panel.rows[250].dom.classList.contains('is-match'), true)
  panel.stopFollowing()
  const top = panel.list.scrollTop
  data.recognizing = false
  await panel.load()
  assert.ok(applyTranslation(data, { id: 250, zh: '最后', translationStatus: 'translated' }))
  panel.updateTranslation(250)
  assert.equal(panel.list.scrollTop, top)
  assert.match(panel.rows[250].dom.textContent, /最後最后/)
  assert.equal(panel.activeWord.textContent, '最後')
})

test('桌面端先展示日语原文，补译当前句保留逐词高亮、复听和其他行', async context => {
  const data = normalizeTranscript({ version: 3, language: 'ja', partial: true, processing: true,
    segments: ['今日は。', '明日は。'].map((text, id) => ({
      text, en: '', zh: '', start: id, end: id + 1, translationStatus: 'pending',
      words: [{ text, start: id, end: id + 1 }]
    })) })
  const video = mediaDocument().createElement('video')
  const panel = new VideoLearningView({ video, service: { transcript: () => data, retry: async () => {} } })
  context.after(() => panel.destroy())
  await new Promise(setImmediate)
  assert.match(panel.rows[0].dom.textContent, /今日は。/)
  assert.match(panel.rows[1].dom.textContent, /明日は。/)
  assert.doesNotMatch(panel.list.textContent, /等待翻译|重试这句/)
  panel.rows[0].dom.childNodes[0].childNodes[1].click()
  panel.stopFollowing()
  panel.list.scrollTop = 147
  const other = panel.rows[1], words = data.segments[0].words
  assert.ok(applyTranslation(data, { id: 0, zh: '今天。', translationStatus: 'translated', text: '不可覆盖', start: 123 }))
  panel.updateTranslation(0)
  assert.equal(panel.rows[1], other)
  assert.equal(panel.activeWord.textContent, '今日は。')
  assert.equal(panel.rows[0].row.words, words)
  assert.equal(panel.loop.start, 0)
  assert.equal(panel.list.scrollTop, 147)
  assert.match(panel.rows[0].dom.textContent, /今日は。今天。/)
  assert.equal(data.counts.translated, 1)
  assert.equal(applyTranslation(data, { id: 10, zh: '无效', translationStatus: 'translated' }), false)
  data.processing = false
  await panel.load()
  assert.equal(panel.rows[1].retry.disabled, false)
  assert.equal(applyTranslation(data, { id: 1, zh: '过期', translationStatus: 'translated' }), false)
})

test('行高随换行、翻译和解析展开变化时保持可见句子的偏移', () => {
  const window = new SubtitleWindow(30000)
  const top = window.offsets[1000] + 21
  const next = window.measure([[990, 129], [991, 100], [1002, 230]], top)
  assert.equal(next, top + 21)
  assert.equal(window.indexAt(next), 1000)
  assert.equal(next - window.offsets[1000], 21)
  assert.equal(window.measure([[990, 129]], next), null)
  assert.deepEqual(window.range(window.offsets[30000] - 300, 300), [29987, 30000])
})

for (const count of [3000, 30000]) test(`长字幕 ${count} 句只渲染附近行，跨屏搜索、补译、复听和跟随可用`, async context => {
  const data = normalizeTranscript({ version: 3, language: 'en', partial: true, processing: true,
    segments: Array.from({ length: count }, (_, i) => {
      const text = i === count - 1 ? 'Last' : 'Hello'
      const start = i / 2, end = start + 0.5
      return { text, en: text, zh: '', start, end, translationStatus: 'pending', words: [{ text, start, end }] }
    }) })
  const video = mediaDocument().createElement('video')
  const panel = new VideoLearningView({ video, service: { transcript: () => data } })
  context.after(() => panel.destroy())
  await new Promise(setImmediate)
  const search = term => { panel.search.value = term; panel.search.dispatchEvent(new Event('input')) }
  assert.ok(panel.rowHost.childNodes.length < 40)
  assert.equal(panel.rows[count - 1], undefined)
  search('LAST')
  assert.ok(panel.rows[count - 1].dom.classList.contains('is-match'))
  assert.equal(panel.rows[0], undefined)
  assert.equal(video.currentTime, 0)
  assert.equal(panel.follow, false)
  const mid = count / 2
  search('你好')
  assert.equal(panel.counter.textContent, '无匹配')
  const matchesTerm = context.mock.method(panel, 'matchesTerm')
  for (const id of [mid, count - 1]) {
    assert.ok(applyTranslation(data, { id, zh: '你好', translationStatus: 'translated' }))
    panel.updateTranslation(id)
  }
  assert.equal(panel.counter.textContent, '1 / 2')
  assert.equal(matchesTerm.mock.callCount(), 2)
  for (const [zh, expected] of [['你好', '2 / 3'], ['改译', '1 / 2']]) {
    assert.ok(applyTranslation(data, { id: 1, zh, translationStatus: 'translated' }))
    panel.updateTranslation(1)
    assert.equal(panel.counter.textContent, expected)
    assert.equal(panel.matches[panel.matchIndex], mid)
  }
  panel.forward.click()
  panel.back.click()
  assert.match(panel.rows[mid].dom.textContent, /Hello你好/)
  panel.followButton.click()
  assert.ok(panel.activeWord.classList.contains('is-speaking'))
  video.currentTime = (count - 1) / 2
  video.dispatchEvent(new Event('seeking'))
  assert.equal(panel.activeWord.textContent, 'Last')
  panel.rows[count - 1].dom.childNodes[0].childNodes[1].click()
  assert.equal(panel.loop.end, count / 2)
  video.currentTime = count / 2
  video.dispatchEvent(new Event('timeupdate'))
  assert.equal(video.paused, true)
  assert.ok(panel.rowHost.childNodes.length < 40)
})

test('词级查找使用真实时间区间，空白间隔、句尾和拖动均不借用相邻词', () => {
  const data = normalizeTranscript(transcript)
  for (const [time, index] of [[0, -1], [1, 0], [2.9, 0], [3, -1], [4, -1], [5, 1], [6, -1]]) assert.equal(timedIndex(data.segments, time), index)
  assert.equal(timedIndex(data.segments[0].words, 1.4), -1)
  assert.equal(timedIndex(data.segments[0].words, 1.5), 1)
  assert.equal(sourceLanguage('en-US'), 'en')
  assert.equal(sourceLanguage('zh'), 'zh')
  assert.equal(sourceLanguage('fr'), null)
  const parts = wordParts(data.segments[0], 'en')
  assert.equal(parts.map(part => part.text).join(''), 'We need help.')
  assert.deepEqual(parts.filter(part => part.start !== undefined).map(part => part.start), [1, 1.5, 2.2])
  assert.deepEqual(wordParts(data.segments[0], 'zh'), [{ text: '我们需要帮助。' }])
})

test('中文只合并有真实时间信息的识别单元，旧字幕保留全文而不伪造逐词时间', () => {
  const row = { text: '我们需要帮助。', zh: '我们需要帮助。', words: [
    { text: '我', start: 0, end: 0.1 }, { text: '们', start: 0.1, end: 0.3 },
    { text: '需要', start: 0.4, end: 0.8 }, { text: '帮助。', start: 1, end: 2 }
  ] }
  const parts = wordParts(row, 'zh')
  assert.equal(parts.map(part => part.text).join(''), row.text)
  assert.equal(parts[0].text, '我们')
  assert.equal(parts[0].start, 0)
  assert.equal(parts[0].end, 0.3)
  const legacy = normalizeTranscript({ language: 'en', segments: transcript.segments.map(({ words, ...row }) => row) })
  assert.equal(legacy.version, 1)
  assert.deepEqual(wordParts(legacy.segments[0], 'en'), [{ text: 'We need help.' }])
  assert.throws(() => normalizeTranscript({ language: 'en', segments: [{ ...transcript.segments[0], end: NaN }] }), /时间轴无效/)
})

test('双语学习区逐词高亮、逐帧同步、点击跳转、暂停和原句复听，译文没有词高亮', async context => {
  const doc = mediaDocument(async () => jsonResponse(transcript))
  const video = doc.createElement('video')
  const panel = new VideoLearningView({ video, id: 'fixture' })
  context.after(() => panel.destroy())
  await new Promise(setImmediate)
  assert.equal(panel.rows.length, 2)
  video.currentTime = 1.7; await video.play()
  assert.equal(panel.rows[0].words[1].dom.classList.contains('is-speaking'), true)
  assert.equal(panel.rows[0].dom.childNodes[2].textContent, '我们需要帮助。')
  assert.equal(panel.rows[0].dom.childNodes[2].childNodes.length, 0)
  video.currentTime = 2.4; doc.defaultView.stepFrame()
  assert.equal(panel.rows[0].words[1].dom.classList.contains('is-speaking'), false)
  assert.equal(panel.rows[0].words[2].dom.classList.contains('is-speaking'), true)
  video.pause()
  assert.equal(doc.defaultView.frames.size, 0)
  assert.equal(panel.activeWord, panel.rows[0].words[2].dom)
  panel.rows[1].words[1].dom.click()
  assert.equal(video.currentTime, 5.5)
  assert.equal(video.paused, false)
  panel.rows[0].dom.childNodes[0].childNodes[1].click()
  assert.equal(video.currentTime, 1)
  video.dispatchEvent(new Event('seeking'))
  assert.equal(panel.loop.end, 3)
  video.currentTime = 3.01; doc.defaultView.stepFrame()
  assert.equal(video.paused, true)
  assert.equal(panel.activeWord, null)
  panel.list.dispatchEvent(new Event('wheel'))
  assert.equal(panel.follow, false)
  panel.followButton.click()
  assert.equal(panel.follow, true)
  panel.toggleButton.click()
  assert.equal(panel.content.hidden, true)
  panel.toggleButton.click()
  assert.equal(panel.content.hidden, false)
  const signal = panel.controller.signal
  panel.destroy()
  assert.equal(signal.aborted, true)
  assert.equal(doc.defaultView.frames.size, 0)
})

test('中文原视频只高亮中文；查看解析暂停自动滚动，结果作为文本呈现并在本次查看中复用', async context => {
  let analyses = 0
  const row = { ...transcript.segments[0], text: '我们需要帮助。', words: [{ text: '我们', start: 1, end: 1.3 }, { text: '需要', start: 1.5, end: 2 }, { text: '帮助。', start: 2.2, end: 3 }] }
  const doc = mediaDocument(async (url, options) => {
    if (!url.endsWith('/analysis')) return jsonResponse({ language: 'zh', segments: [row] })
    analyses++; assert.equal(options.method, 'POST')
    return jsonResponse({ model: 'qwen:local', lesson: { ...lesson, paragraphs: ['<script>text only</script>', ...lesson.paragraphs] } })
  })
  const video = doc.createElement('video')
  const panel = new VideoLearningView({ video, id: 'fixture' })
  context.after(() => panel.destroy())
  await new Promise(setImmediate)
  video.currentTime = 1.7; video.dispatchEvent(new Event('timeupdate'))
  assert.equal(panel.activeWord.textContent, '需要')
  assert.equal(panel.rows[0].dom.childNodes[2].childNodes.length, 0)
  const view = panel.rows[0]
  panel.studySelect.value = 'en'; panel.studySelect.dispatchEvent(new Event('change'))
  await panel.toggleLesson(view)
  assert.equal(panel.follow, false)
  assert.equal(view.detail.hidden, false)
  assert.match(view.detail.textContent, /<script>text only<\/script>/)
  assert.match(view.detail.textContent, /解析针对英文译句/)
  assert.equal(view.detail.childNodes.some(child => child.localName === 'h4'), false)
  const prose = view.detail.childNodes.find(child => child.className === 'video-learning-prose')
  assert.equal(prose.childNodes.length, lesson.paragraphs.length + 1)
  const example = view.detail.childNodes.find(child => child.localName === 'blockquote')
  assert.equal(example.childNodes[0].textContent, lesson.examples[0].en)
  assert.equal(example.childNodes[1].textContent, lesson.examples[0].zh)
  assert.ok(view.detail.childNodes.every(child => child.localName !== 'script'))
  await panel.toggleLesson(view); await panel.toggleLesson(view)
  assert.equal(analyses, 1)
  panel.studySelect.value = 'zh'; panel.studySelect.dispatchEvent(new Event('change'))
  await panel.toggleLesson(view)
  assert.equal(analyses, 2)
  assert.doesNotMatch(view.detail.textContent, /译句/)
  assert.equal(panel.studySelect.disabled, false)
})

test('解析中滚离该行再返回能接收结果，跨屏复用解析且不保留原来的行元素', async context => {
  const data = normalizeTranscript({ language: 'en', segments: Array.from({ length: 200 }, (_, i) => ({
    start: i, end: i + 1, en: 'Hello', text: 'Hello', zh: '你好'
  })) })
  const video = mediaDocument().createElement('video')
  let finish, calls = 0
  const panel = new VideoLearningView({ video, service: {
    transcript: () => data,
    analyze: () => new Promise(resolve => { calls++; finish = resolve })
  } })
  context.after(() => panel.destroy())
  await new Promise(setImmediate)
  const original = panel.rows[0]
  const pending = panel.toggleLesson(original)
  panel.scrollToIndex(175)
  assert.equal(panel.rows[0], undefined)
  panel.scrollToIndex(0)
  assert.notEqual(panel.rows[0], original)
  assert.equal(panel.rows[0].detail.getAttribute('aria-busy'), 'true')
  finish({ model: 'local', lesson })
  await pending
  assert.match(panel.rows[0].detail.textContent, /We need help/)
  panel.scrollToIndex(175)
  panel.scrollToIndex(0)
  assert.equal(panel.rows[0].detail.hidden, false)
  await panel.toggleLesson(panel.rows[0])
  await panel.toggleLesson(panel.rows[0])
  assert.equal(calls, 1)
  assert.match(panel.rows[0].detail.textContent, /We need help/)
})

test('本地解析接受自然段而不要求固定栏目，拒绝空讲解和旧模板，生成失败可重试', async () => {
  assert.deepEqual(validateLesson(lesson), lesson)
  assert.deepEqual(validateLesson({ paragraphs: [' 简单句可以简短讲解。 '], examples: [] }), { paragraphs: ['简单句可以简短讲解。'], examples: [] })
  assert.throws(() => validateLesson({ meaning: 'incomplete' }), /解析/)
  for (const paragraphs of [[], ['  '], ['太长'.repeat(1000)], Array(9).fill('讲解')]) {
    assert.throws(() => validateLesson({ paragraphs, examples: [] }), /解析/)
  }
  assert.throws(() => validateLesson({ paragraphs: ['讲解'], examples: [{ en: 'Example.' }] }), /解析/)
  let attempts = 0
  const request = async (base, endpoint, body, timeout) => {
    attempts++
    assert.equal(base, 'http://127.0.0.1:11434')
    assert.equal(endpoint, '/api/chat')
    assert.equal(timeout, 180000)
    assert.match(body.messages[1].content, /没有听到音频/)
    assert.match(body.messages[1].content, /不能声称英文译句是原声/)
    return { message: { content: attempts === 1 ? '{}' : JSON.stringify(lesson) } }
  }
  assert.deepEqual(await generateLesson(normalizeTranscript(transcript), 0, { ollama: 'http://127.0.0.1:11434' }, 'qwen:local', request), lesson)
  assert.equal(attempts, 2)
  let chinesePrompt = ''
  await generateLesson(normalizeTranscript(transcript), 0, {}, 'qwen:local', async (_base, _endpoint, body) => {
    chinesePrompt = body.messages[1].content
    return { message: { content: JSON.stringify(lesson) } }
  }, undefined, 'zh')
  assert.match(chinesePrompt, /本次学习语言为 中文/)
  assert.match(chinesePrompt, /带声调拼音/)
})

test('讲解能看到前后各两句和原文，边界不重复当前句，提示词要求结合语境挑重点', async () => {
  const data = { language: 'en', segments: Array.from({ length: 5 }, (_, index) => ({ text: `source ${index}`, en: `en ${index}`, zh: `zh ${index}` })) }
  assert.deepEqual(lessonContext(data, 0), { before: [], after: [{ source: 'source 1', en: 'en 1', zh: 'zh 1' }, { source: 'source 2', en: 'en 2', zh: 'zh 2' }] })
  assert.equal(lessonContext(data, 4).after.length, 0)
  await generateLesson(data, 2, {}, 'qwen:local', async (_base, _endpoint, body) => {
    const prompt = body.messages[1].content
    const input = JSON.parse(prompt.split('\n').at(-1))
    assert.equal(input.current.source, 'source 2')
    assert.deepEqual(input.context.before.map(row => row.source), ['source 0', 'source 1'])
    assert.deepEqual(input.context.after.map(row => row.source), ['source 3', 'source 4'])
    assert.match(prompt, /优先识别完整搭配/)
    assert.match(prompt, /不要栏目标题/)
    assert.match(prompt, /不硬凑发音现象/)
    assert.match(prompt, /字幕是片段或识别可疑时直说/)
    return { message: { content: JSON.stringify(lesson) } }
  })
})

test('没有练习例句时不显示空栏目，旧服务回复给出刷新提示', context => {
  const doc = mediaDocument(async () => jsonResponse(transcript))
  const panel = new VideoLearningView({ video: doc.createElement('video'), id: 'fixture' })
  context.after(() => panel.destroy())
  const container = doc.createElement('div')
  panel.language = 'en'
  panel.renderLesson(container, { model: 'qwen:local', lesson: { paragraphs: ['一句连贯的讲解。'], examples: [] } })
  assert.equal(container.childNodes.length, 2)
  assert.equal(container.childNodes[0].textContent, '一句连贯的讲解。')
  assert.equal(container.childNodes[0].localName, 'div')
  panel.renderLesson(container, { model: 'qwen:local', lesson: { meaning: '旧版模板' } })
  assert.match(container.textContent, /重启 npm run dev/)
})

test('处理期间先展示原文，逐句补译，失败保留错误与时间轴，轮询不丢失滚动和已展开内容', async context => {
  let current = { ...structuredClone(transcript), version: 3, partial: true, processing: true }
  current.segments = current.segments.map((row, index) => ({ ...row, zh: '', translationStatus: index === 0 ? 'translating' : 'pending' }))
  let retryBody, retries = 0
  const doc = mediaDocument(async (url, options) => {
    if (url.endsWith('/retry')) {
      retries++; retryBody = JSON.parse(options.body)
      current.processing = true
      return jsonResponse({ state: 'translating', progress: 70, detail: '正在重试' })
    }
    return jsonResponse(structuredClone(current))
  })
  const panel = new VideoLearningView({ video: doc.createElement('video'), id: 'fixture', job: { state: 'translating', progress: 55 } })
  context.after(() => panel.destroy())
  await new Promise(setImmediate)
  assert.match(panel.rows[0].dom.textContent, /We need help\./)
  assert.match(panel.rows[0].dom.textContent, /正在翻译/)
  assert.match(panel.status.textContent, /已提取 2 句 · 已翻译 0 句/)
  assert.equal(panel.rows[0].analysis.disabled, true)
  assert.equal(panel.retryButton.disabled, true)
  panel.follow = false
  panel.list.scrollTop = 147
  current.segments[0] = { ...current.segments[0], zh: '我们需要帮助。', translationStatus: 'translated' }
  current.segments[1] = { ...current.segments[1], translationStatus: 'error', translationError: '本地回复缺少译文' }
  current.processing = false; current.partial = false
  await panel.load()
  assert.match(panel.rows[0].dom.textContent, /我们需要帮助。/)
  assert.match(panel.rows[1].dom.textContent, /已跳过：本地回复缺少译文/)
  assert.equal(panel.rows[1].row.start, 5)
  assert.equal(panel.retryButton.disabled, false)
  assert.equal(panel.list.scrollTop, 147)
  const first = panel.rows[0]
  first.detail.hidden = false
  first.detail.textContent = '已经展开的解析'
  await panel.load()
  assert.equal(panel.rows[0], first)
  assert.equal(first.detail.hidden, false)
  assert.match(first.detail.textContent, /已经展开/)
  assert.equal(panel.follow, false)
  panel.rows[1].retry.click()
  await new Promise(setImmediate)
  assert.equal(retries, 1)
  assert.deepEqual(retryBody, { segmentId: 1 })
  assert.equal(panel.retryButton.disabled, true)
  assert.match(panel.status.textContent, /正在本机处理/)
  assert.equal(panel.rows[0], first)
  current.segments[1] = { ...current.segments[1], zh: '谢谢。', translationStatus: 'translated', translationError: '' }
  current.partial = false; current.processing = false
  panel.updateJob({ state: 'complete', progress: 100, subtitleRevision: 'retry-finished' })
  await new Promise(setImmediate)
  assert.equal(panel.retryButton.hidden, true)
  assert.match(panel.rows[1].dom.textContent, /谢谢。/)
  assert.equal(panel.rows[1].retry, undefined)
  assert.equal(panel.rows[0], first)
})

test('隐私库复用字幕全文与跳转，不挂载编辑、解析或重试，关闭后清理搜索与字幕', async () => {
  const video = mediaDocument().createElement('video')
  let calls = 0
  const forbidden = () => { calls++ }
  const data = normalizeTranscript(transcript)
  data.segments[0].translationStatus = 'error'
  const panel = new VideoLearningView({ video, service: {
    readOnly: true, transcript: () => data, edit: forbidden, analyze: forbidden, retry: forbidden
  } })
  await new Promise(setImmediate)
  assert.doesNotMatch(panel.dom.textContent, /编辑|查看解析|重试|解析语言/)
  assert.match(panel.dom.textContent, /我们需要帮助/)
  panel.search.value = '帮助'
  panel.search.dispatchEvent(new Event('input'))
  assert.deepEqual(panel.matches, [0])
  panel.rows[1].dom.childNodes[1].click()
  assert.equal(video.currentTime, 5)
  await panel.toggleLesson(panel.rows[0])
  await panel.retryTranslations(0)
  assert.equal(calls, 0)
  panel.destroy()
  assert.equal(panel.search.value, '')
  assert.equal(panel.rows.length, 0)
  assert.equal(panel.dom.textContent, '')
  assert.equal(panel.transcript, null)
  assert.equal(video.ownerDocument.defaultView.frames.size, 0)
})
