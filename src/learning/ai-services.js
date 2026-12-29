export const roles = ['视频识别', '歌词识别', '字幕翻译', '歌词翻译']
export const speechModels = ['qwen-audio-3.1-asr-flash', 'qwen-audio-3.0-asr-flash']

export function defaults(kind, provider = 'bailian') {
  const speech = kind === 'speech'
  return {
    kind, provider, name: '', model: provider === 'bailian' ? (speech ? speechModels[0] : 'qwen-plus') : (speech ? 'whisper-1' : ''),
    workspace: '', region: 'cn-beijing', base: provider === 'openai' ? 'https://api.openai.com/v1' : '',
    timeout: 120, speakers: false, dialect: false, hints: [], context: '', vocabularyId: '',
    vocabulary: {}, temperature: 0, instruction: ''
  }
}

export function routesFor(settings, lyrics) {
  function resolve(i) {
    const slot = settings?.routes?.[i]
    if (slot == null) return null
    const entry = settings.profiles[slot]
    if (!entry?.id || entry.profile.kind !== (i < 2 ? 'speech' : 'translation')) throw Error('请检查设置中的 AI 服务默认模型')
    return entry
  }
  return { speech: resolve(lyrics ? 1 : 0), translation: resolve(lyrics ? 3 : 2) }
}

export function serviceLabel({ profile: p }) {
  const provider = p.provider === 'bailian' ? '百炼 · ' + (p.region === 'cn-beijing' ? '北京' : '新加坡') : new URL(p.base).host
  return [p.name, provider, p.model].join(' · ')
}

export function prepareProfile(item, index) {
  if (!item) return null
  const { languages, hotwords, ...p } = item
  const fail = reason => { throw Error('模型 ' + (index + 1) + ' · ' + reason) }
  if (!p.name.trim() || !p.model.trim()) fail('请输入名称和模型 ID')
  p.hints = languages.split(/[,，\s]+/).filter(Boolean)
  if (p.hints.length > 4 || p.hints.some(c => !/^[a-z]{2,3}$/.test(c))) fail('最多填写 4 个语言代码')
  if (!Number.isInteger(p.timeout) || p.timeout < 5 || p.timeout > 600) fail('超时应为 5 到 600 秒')
  try { p.vocabulary = JSON.parse(hotwords.trim() || '{}') } catch { fail('即时热词需要填写 JSON 对象') }
  if (!p.vocabulary || typeof p.vocabulary !== 'object' || Array.isArray(p.vocabulary) ||
    Object.values(p.vocabulary).some(w => ![1, 2, 3, 4, 5, 50].includes(w))) fail('热词权重可选 1 到 5 或 50')
  return p
}
