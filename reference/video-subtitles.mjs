import { spawn, execFile } from 'node:child_process'
import { createReadStream, createWriteStream } from 'node:fs'
import fs from 'node:fs/promises'
import path from 'node:path'
import { createHash, randomUUID } from 'node:crypto'
import { fileURLToPath } from 'node:url'
import { Transform } from 'node:stream'
import { pipeline } from 'node:stream/promises'
import { promisify } from 'node:util'
import { loadSubtitleConfig, saveSubtitleConfig } from './video-subtitle-config.mjs'
import { normalizeTranscript } from '../src/utils/video-transcript.js'
import { generateLesson, lessonContext, LESSON_VERSION, validateLesson } from './video-learning.mjs'
import { audioSelection, embeddedSelection, mediaSource, ocrSelection, probeVideoMedia } from './video-media.mjs'

const run = promisify(execFile)
const worker = fileURLToPath(new URL('./video-subtitles/pipeline.py', import.meta.url))
const defaultRoot = fileURLToPath(new URL('../videos/', import.meta.url))
const videoTypes = new Set(['.mp4', '.mov', '.m4v', '.webm', '.mkv'])
const jobId = /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/
const outputs = new Set(['preview.mp4', 'subtitled.mp4', 'edited.mp4', 'zh.vtt', 'en.vtt', 'bilingual.vtt', 'zh.srt', 'en.srt', 'bilingual.srt', 'transcript.json'])
const runningStates = new Set(['uploading', 'extracting', 'transcribing', 'translating', 'encoding', 'muxing', 'queued'])
const failure = (status, message) => Object.assign(new Error(message), { status })
const offlineEnv = () => ({ ...process.env, HF_HUB_OFFLINE: '1', TRANSFORMERS_OFFLINE: '1', HF_HUB_DISABLE_TELEMETRY: '1', DO_NOT_TRACK: '1', PYTHONUNBUFFERED: '1' })

export function localOllamaUrl(value = 'http://127.0.0.1:11434') {
  const url = new URL(value)
  if (url.protocol !== 'http:' || !['127.0.0.1', '[::1]'].includes(url.hostname) || url.username || url.password || url.pathname !== '/' || url.search || url.hash) {
    throw failure(400, '字幕翻译只接受本机回环地址，例如 http://127.0.0.1:11434')
  }
  return url.origin
}

async function localJson(base, endpoint, body, timeout = 5000, signal) {
  const response = await fetch(`${localOllamaUrl(base)}${endpoint}`, {
    method: body ? 'POST' : 'GET', headers: body ? { 'Content-Type': 'application/json' } : undefined,
    body: body ? JSON.stringify(body) : undefined, redirect: 'error',
    signal: signal ? AbortSignal.any([signal, AbortSignal.timeout(timeout)]) : AbortSignal.timeout(timeout)
  })
  if (!response.ok) throw new Error(`本地 Ollama 返回 ${response.status}`)
  return response.json()
}

const configuration = loadSubtitleConfig

export async function subtitleDependencies() {
  let config
  try { config = await configuration() } catch (error) { return { ready: false, checks: [{ label: '本地翻译服务', ok: false, detail: error.message }], models: [] } }
  const results = await Promise.allSettled([
    run(config.ffmpeg, ['-version'], { timeout: 5000, maxBuffer: 128 * 1024 }),
    run(config.ffprobe, ['-version'], { timeout: 5000, maxBuffer: 128 * 1024 }),
    run(config.python, [worker, '--check', '--whisper-model', config.whisper], { env: offlineEnv(), timeout: 10000, maxBuffer: 128 * 1024 }),
    localJson(config.ollama, '/api/tags')
  ])
  let python = {}
  if (results[2].status === 'fulfilled') {
    try { python = JSON.parse(results[2].value.stdout) } catch {}
  }
  const models = results[3].status === 'fulfilled' && Array.isArray(results[3].value.models)
    ? results[3].value.models.filter(model => typeof model.name === 'string' && !/cloud/i.test(model.name) && !model.remote_model && !model.remote_host).map(model => model.name) : []
  const checks = [
    { label: '视频处理工具', ok: results[0].status === 'fulfilled' && results[1].status === 'fulfilled', detail: '需要本地 FFmpeg 和 ffprobe' },
    { label: '语音识别运行库', ok: Boolean(python.runtime), detail: '需要本地 Python 环境中的 faster-whisper' },
    { label: '语音识别模型', ok: Boolean(python.model), detail: '在本地模型设置中填写已下载的完整 faster-whisper 模型目录' },
    { label: '本地翻译模型', ok: models.length > 0, detail: '启动本机 Ollama，并准备支持结构化输出的本地模型' }
  ]
  return { ready: checks.every(check => check.ok), checks, models, config }
}

export function launchSubtitleWorker(job, directory, config, onProgress) {
  const child = spawn(config.python, [worker, '--directory', directory, '--input', job.input,
    '--whisper-model', config.whisper, '--translation-model', job.model, '--language', job.language,
    '--ollama-url', config.ollama, '--device', config.device, '--ffmpeg', config.ffmpeg, '--ffprobe', config.ffprobe,
    ...(job.kind === 'prepare' ? ['--prepare-only'] : []),
    ...(job.forceTranscode ? ['--force-transcode'] : []),
    ...(job.kind === 'retry' ? ['--retry-translations', ...(Number.isSafeInteger(job.retrySegmentId) ? ['--segment-id', String(job.retrySegmentId)] : [])] : []),
    ...(job.audioOptions ? ['--audio-options', JSON.stringify(job.audioOptions)] : []),
    ...(job.embedSubtitles === false ? ['--no-subtitle-mux'] : []),
    ...(job.kind === 'audio' ? ['--edit-audio', ...(job.previousState === 'complete' && job.embedSubtitles !== false ? ['--preserve-subtitles'] : [])] : []),
    ...(job.kind === 'embedded' ? ['--extract-subtitles', '--subtitle-track', String(job.embedded.track), '--subtitle-language', job.embedded.language,
      ...(job.embedded.companion === null ? [] : ['--companion-track', String(job.embedded.companion)])] : []),
    ...(job.kind === 'ocr' ? ['--ocr-subtitles', '--subtitle-language', job.ocr.language, '--ocr-interval', String(job.ocr.interval), '--ocr-crop', String(job.ocr.crop)] : [])
  ], { env: offlineEnv(), stdio: ['ignore', 'pipe', 'pipe'], windowsHide: true })
  let pending = '', stderr = '', workerError = ''
  const done = new Promise((resolve, reject) => {
    child.stdout.setEncoding('utf8')
    child.stderr.setEncoding('utf8')
    child.stdout.on('data', chunk => {
      pending += chunk
      if (pending.length > 128 * 1024) { workerError = '字幕处理进程返回内容过大'; child.kill('SIGTERM'); return }
      const lines = pending.split('\n')
      pending = lines.pop()
      for (const line of lines) {
        try {
          const event = JSON.parse(line)
          if (event.stage === 'error') workerError = event.detail
          else if (event.stage !== 'complete') onProgress(event)
        } catch {}
      }
    })
    child.stderr.on('data', chunk => { stderr = (stderr + chunk).slice(-4000) })
    child.once('error', reject)
    child.once('close', code => code === 0 && !workerError ? resolve() : reject(new Error(workerError || stderr || '本地字幕处理进程已停止')))
  })
  return { done, cancel: () => child.kill('SIGTERM') }
}

export function createSubtitleService({ root = defaultRoot, dependencies = subtitleDependencies, config = configuration, launch = launchSubtitleWorker, saveConfig = saveSubtitleConfig, requestModel = localJson, probe = probeVideoMedia, createUploadStream = createWriteStream } = {}) {
  const jobs = new Map()
  let initialized, writing = Promise.resolve(), active = null
  let lessonActive = null
  const lessonRequests = new Map()
  const lifetime = new AbortController()
  const index = path.join(root, 'index.json')
  const persist = () => {
    const snapshot = JSON.stringify([...jobs.values()]) + '\n'
    writing = writing.catch(() => {}).then(async () => {
      await fs.mkdir(root, { recursive: true })
      const temporary = path.join(root, '.index.tmp')
      await fs.writeFile(temporary, snapshot)
      await fs.rename(temporary, index)
    })
    return writing
  }
  const initialize = () => initialized ||= (async () => {
    let saved
    try { saved = JSON.parse(await fs.readFile(index, 'utf8')) } catch (error) {
      if (error.code === 'ENOENT') return
      throw failure(500, '无法读取本地视频任务清单，请检查 videos/index.json')
    }
    if (!Array.isArray(saved)) throw failure(500, '本地视频任务清单格式无效')
    for (const item of saved) {
      if (!jobId.test(item?.id)) continue
      if (runningStates.has(item.state)) Object.assign(item, { state: 'interrupted', detail: '开发服务已重启，请重新选择视频生成字幕' })
      jobs.set(item.id, item)
    }
  })()
  const get = async id => {
    await initialize()
    await writing
    if (!jobId.test(id) || !jobs.has(id)) throw failure(404, '找不到该视频任务')
    return { ...jobs.get(id) }
  }
  const readJson = async (id, name) => {
    const file = path.join(root, id, name)
    const info = await fs.lstat(file).catch(() => null)
    if (!info?.isFile()) throw failure(404, '字幕全文尚未生成，请重新生成字幕')
    if (info.size > 32 * 1024 * 1024) throw failure(413, '字幕数据过大')
    return JSON.parse(await fs.readFile(file, 'utf8'))
  }
  const readPlayback = async job => {
    let value
    try { value = await readJson(job.id, 'playback.json') } catch (error) {
      if (error.status !== 404) throw error
      return { file: 'preview.mp4', contentType: 'video/mp4', mode: 'legacy' }
    }
    if (!value || !['source', 'preview.mp4'].includes(value.file) || !['video/mp4', 'video/webm'].includes(value.contentType)
      || !['direct', 'remux', 'audio', 'transcode', 'legacy'].includes(value.mode)
      || value.file === 'preview.mp4' && value.contentType !== 'video/mp4'
      || value.file === 'source' && (value.contentType === 'video/webm' ? job.input !== 'source.webm' : !/^source\.(mp4|m4v)$/.test(job.input))) {
      throw new Error('播放文件信息无效')
    }
    return { file: value.file, contentType: value.contentType, mode: value.mode }
  }
  const transcript = async id => {
    const job = await get(id)
    let data
    try { data = await readJson(id, 'subtitle-progress.json') } catch (error) { if (error.status !== 404) throw error }
    data ||= await readJson(id, 'transcript.json')
    return normalizeTranscript({ ...data, partial: job.state !== 'complete', processing: runningStates.has(job.state) })
  }
  const media = async id => {
    const job = await get(id)
    const source = mediaSource(root, job)
    const stat = await fs.lstat(source).catch(() => null)
    if (!stat?.isFile()) throw failure(404, '原视频文件已移走，无法管理音轨或提取已有字幕')
    const info = await probe(source, await config())
    return { ...info, selection: job.audioOptions || { keep: info.audio.map(track => track.index), selected: info.audio[0]?.index ?? null, channel: 'all' } }
  }
  const displayOptions = (value, job = {}) => {
    const subtitleDisplay = value.subtitleDisplay ?? job.subtitleDisplay ?? 'bilingual'
    if (!['bilingual', 'zh', 'en', 'off'].includes(subtitleDisplay)) throw failure(400, '字幕显示选项无效')
    const embed = value.embedSubtitles ?? job.embedSubtitles ?? true
    if (![true, false, 'true', 'false'].includes(embed)) throw failure(400, '导出字幕选项无效')
    return { subtitleDisplay, embedSubtitles: embed === true || embed === 'true' }
  }
  const analyze = async (id, segmentId, { language = 'en' } = {}) => {
    const data = await transcript(id)
    if (!['en', 'zh'].includes(language)) throw failure(400, '解析语言只支持中文或英语')
    if (!Number.isSafeInteger(segmentId) || segmentId < 0 || !data.segments[segmentId]) throw failure(400, '字幕句子不存在')
    if (data.segments[segmentId].translationStatus && data.segments[segmentId].translationStatus !== 'translated') throw failure(409, '这句字幕尚未翻译完成，请先重试翻译')
    const settings = await config()
    const job = await get(id)
    const model = settings.translationModel || job.model
    if (typeof model !== 'string' || !/^[A-Za-z0-9][A-Za-z0-9._:/-]{0,199}$/.test(model) || /cloud/i.test(model)) throw failure(400, '请选择已安装的本地解析模型')
    const key = createHash('sha256').update(JSON.stringify({ version: LESSON_VERSION, id, segmentId, model, studyLanguage: language, language: data.language,
      current: data.segments[segmentId], context: lessonContext(data, segmentId) })).digest('hex')
    const name = `lesson-${segmentId}-${language}.json`
    try {
      const saved = await readJson(id, name)
      if (saved.key === key) return { ...saved, lesson: validateLesson(saved.lesson), cached: true }
    } catch (error) { if (error.code === 'EACCES') throw error }
    if (lessonRequests.has(key)) return lessonRequests.get(key)
    if (active || lessonActive) throw failure(409, '本地模型正在处理其他任务，请稍后再查看解析')
    lessonActive = key
    const pending = (async () => {
      const info = await (settings.verifyModel ? settings.verifyModel(model) : requestModel(settings.ollama, '/api/show', { model }, 10000, lifetime.signal))
      if (info.remote_model || info.remote_host || !info.model_info || !Object.keys(info.model_info).length) throw failure(400, '解析仅支持完整安装在本机的模型')
      const lesson = await generateLesson(data, segmentId, settings, model, requestModel, lifetime.signal, language)
      if (lifetime.signal.aborted) throw failure(503, '本地服务已关闭')
      const result = { key, model, segmentId, language, lesson, createdAt: new Date().toISOString() }
      const temporary = path.join(root, id, `${name}.tmp`)
      await fs.writeFile(temporary, JSON.stringify(result) + '\n')
      await fs.rename(temporary, path.join(root, id, name))
      return { ...result, cached: false }
    })()
    lessonRequests.set(key, pending)
    try { return await pending } finally { lessonRequests.delete(key); if (lessonActive === key) lessonActive = null }
  }
  async function update(id, patch) {
    const item = jobs.get(id)
    if (!item) return
    Object.assign(item, patch)
    await persist()
  }
  async function execute(job, directory, settings) {
    const current = active
    try {
      if (current.cancelled) return
      const process = launch(job, directory, settings, event => {
        if (current.cancelled || !runningStates.has(event.stage)) return
        void update(job.id, { state: event.stage, progress: Math.max(0, Math.min(99, Number(event.progress) || 0)), detail: String(event.detail || '').slice(0, 1500),
          ...(event.counts ? { counts: event.counts } : {}) }).catch(() => {})
      })
      current.cancel = process.cancel
      await process.done
      if (current.cancelled) return
      // A successful exit is only complete after every playable/downloadable artifact exists.
      const audioEdit = job.kind === 'audio'
      const hasTranscript = (audioEdit || job.kind === 'prepare') ? job.previousState === 'complete' : true
      const playback = await readPlayback(job)
      const required = audioEdit ? ['preview.mp4', 'edited.mp4', ...(hasTranscript && job.embedSubtitles !== false ? ['subtitled.mp4'] : [])]
        : job.kind === 'prepare' ? ['preview.mp4'] : [...outputs].filter(name => name !== 'edited.mp4' && (name !== 'subtitled.mp4' || job.embedSubtitles !== false))
      const data = hasTranscript ? normalizeTranscript(await readJson(job.id, 'transcript.json')) : null
      for (const output of new Set([playback.file === 'source' ? job.input : 'preview.mp4', ...required.filter(name => name !== 'preview.mp4')])) {
        const info = await fs.stat(path.join(directory, output))
        if (!info.isFile() || !info.size && !(data && data.counts.translated < data.counts.total && output.endsWith('.srt'))) throw new Error('字幕处理结束，但输出文件不完整')
      }
      await fs.rm(path.join(directory, 'audio.wav'), { force: true }).catch(() => {})
      await update(job.id, { state: hasTranscript ? 'complete' : 'ready', playable: true, progress: 100,
        playback,
        ...(data ? { counts: data.counts } : {}),
        ...(job.kind === 'retry' ? { kind: job.previousKind } : {}),
        ...(JSON.stringify(job.playback) !== JSON.stringify(playback) ? { mediaRevision: randomUUID() } : {}),
        ...(audioEdit ? { audioOptions: job.audioOptions, editedAvailable: true, mediaRevision: randomUUID(), kind: job.previousKind }
          : hasTranscript ? { subtitleRevision: randomUUID() } : {}),
        detail: audioEdit ? '音轨设置已应用，可播放或下载处理后的副本' : job.kind === 'prepare' ? '视频已导入，可以管理音轨、提取已有字幕或从语音生成字幕'
          : data?.counts.failed ? `已处理 ${data.counts.total} 句，${data.counts.failed} 句翻译失败已跳过，可在全文中重试`
          : data && data.counts.translated < data.counts.total ? `已翻译 ${data.counts.translated} / ${data.counts.total} 句，可在全文中继续翻译未完成的句子`
          : job.kind === 'embedded' ? '已有字幕已提取，双语全文已就绪' : job.kind === 'ocr' ? '画面字幕已识别，双语全文已就绪；请校对文字和时间'
            : '中英文字幕已生成，可切换或关闭' })
    } catch (error) {
      await fs.rm(path.join(directory, 'audio.wav'), { force: true }).catch(() => {})
      if (!current.cancelled) await update(job.id, { ...(current.restore || { state: 'error' }), detail: String(error.message).slice(0, 1800) }).catch(() => {})
    } finally {
      if (current.cancelled) await fs.rm(path.join(directory, 'audio.wav'), { force: true }).catch(() => {})
      if (active === current) active = null
    }
  }
  return {
    async list() {
      await initialize()
      await writing
      return { jobs: [...jobs.values()].reverse().slice(0, 20).map(item => ({ ...item })) }
    },
    get,
    transcript,
    media,
    analyze,
    dependencies,
    async retry(id, { segmentId, model } = {}) {
      const job = await get(id)
      if (active || lessonActive) throw failure(409, '本地模型正在处理其他任务，请稍后重试')
      const saved = normalizeTranscript(await readJson(id, 'subtitle-progress.json'))
      if (segmentId !== undefined && (!Number.isSafeInteger(segmentId) || segmentId < 0 || !saved.segments[segmentId])) throw failure(400, '字幕句子不存在')
      const pending = saved.segments.filter(row => row.translationStatus !== 'translated' && (segmentId === undefined || segmentId === row.id))
      if (!pending.length) throw failure(400, '没有需要重试的字幕')
      const current = active = { id, cancelled: false, ...(job.state === 'complete' ? { restore: { state: 'complete', kind: job.kind } } : {}) }
      try {
        const settings = await config()
        model ||= settings.translationModel || job.model
        if (typeof model !== 'string' || !/^[A-Za-z0-9][A-Za-z0-9._:/-]{0,199}$/.test(model) || /cloud/i.test(model)) throw failure(400, '重试需要选择已安装的本地模型')
        const info = await (settings.verifyModel ? settings.verifyModel(model) : localJson(settings.ollama, '/api/show', { model }))
        if (info.remote_model || info.remote_host || !info.model_info || !Object.keys(info.model_info).length) throw failure(400, '翻译仅支持完整安装在本机的模型')
        await update(id, { state: 'queued', progress: 55, model, detail: `准备重试 ${pending.length} 句字幕，保留已完成的翻译…` })
        void execute({ ...job, model, kind: 'retry', previousKind: job.kind, retrySegmentId: segmentId }, path.join(root, id), settings)
        return get(id)
      } catch (error) { if (active === current) active = null; throw error }
    },
    async settings(value) {
      if (value !== undefined) {
        if (active || lessonActive) throw failure(409, '请等本地模型处理完成后修改配置')
        await saveConfig(value)
      }
      return config()
    },
    async display(id, value) {
      if (!value || typeof value !== 'object' || Array.isArray(value)) throw failure(400, '字幕显示设置无效')
      const job = await get(id)
      const { subtitleDisplay } = displayOptions(value, job)
      await update(id, { subtitleDisplay })
      return get(id)
    },
    async prepare(id, value = {}) {
      const job = await get(id)
      if (active || lessonActive) throw failure(409, '视频正在处理，请先取消当前任务或等待完成')
      if (!['ready', 'complete', 'error', 'cancelled', 'interrupted'].includes(job.state)) throw failure(409, '请等待文件上传完成')
      if (value.force !== undefined && typeof value.force !== 'boolean') throw failure(400, '兼容转换选项无效')
      if (!(await fs.lstat(mediaSource(root, job)).catch(() => null))?.isFile()) throw failure(404, '原视频文件已移走，请重新选择视频')
      const current = active = { id, cancelled: false, ...(job.playable ? { restore: { state: job.state === 'complete' ? 'complete' : 'ready', kind: job.kind } } : {}) }
      try {
        const settings = await config()
        await update(id, { state: 'queued', progress: 0, detail: value.force ? '准备转换为兼容视频…' : '准备快速导入已上传的视频…' })
        void execute({ ...job, kind: 'prepare', previousState: job.state, forceTranscode: value.force === true }, path.join(root, id), settings)
        return get(id)
      } catch (error) { if (active === current) active = null; throw error }
    },
    async audio(id, value) {
      const job = await get(id)
      if (active || lessonActive) throw failure(409, '本地模型或视频正在处理其他任务')
      if (!job.playable || !['ready', 'complete', 'error', 'cancelled', 'interrupted'].includes(job.state)) throw failure(409, '请先完成视频导入')
      const current = active = { id, cancelled: false, restore: { state: job.state === 'complete' ? 'complete' : 'ready', kind: job.kind } }
      try {
        const selection = audioSelection(value, await media(id))
        const settings = await config()
        await update(id, { state: 'queued', progress: 0, detail: '准备应用音轨设置…' })
        void execute({ ...job, kind: 'audio', audioOptions: selection, previousState: current.restore.state, previousKind: job.kind }, path.join(root, id), settings)
        return get(id)
      } catch (error) { if (active === current) active = null; throw error }
    },
    async start(id, value) {
      const { language = 'auto', source = 'speech' } = value
      let { model } = value
      const job = await get(id)
      if (active || lessonActive) throw failure(409, '本地模型正在处理其他任务')
      if ((!job.playable && job.state !== 'complete') || !['ready', 'complete', 'error', 'cancelled', 'interrupted'].includes(job.state)) throw failure(409, '视频尚未导入完成')
      if (!['auto', 'zh', 'en'].includes(language)) throw failure(400, '原语言选项无效')
      if (!['speech', 'embedded', 'ocr'].includes(source)) throw failure(400, '字幕来源选项无效')
      const display = displayOptions(value, job)
      const current = active = { id, cancelled: false, ...(job.state === 'complete' ? { restore: {
        state: 'complete', kind: job.kind, language: job.language, model: job.model, embedSubtitles: job.embedSubtitles
      } } : {}) }
      try {
        const settings = await config()
        const embedded = source === 'embedded' ? embeddedSelection(value.embedded, await media(id)) : null
        const ocr = source === 'ocr' ? ocrSelection(value.ocr, await media(id)) : null
        model ||= settings.translationModel || job.model || ''
        if (source === 'speech') {
          if (job.audioOptions && !job.audioOptions.keep.length) throw failure(400, '没有保留的音轨，请恢复音轨或提取已有字幕')
          const readiness = await dependencies()
          if (!readiness.ready || !readiness.models.includes(model)) throw failure(503, '请先配置本地语音模型，并选择已安装的翻译模型')
        }
        if (source === 'speech' || source === 'embedded' && embedded.language !== 'bilingual' && embedded.companion === null
          || source === 'ocr' && ocr.language !== 'bilingual') {
          if (!model || /cloud/i.test(model)) throw failure(400, '补译字幕需要选择已安装的本地模型')
          const info = await (settings.verifyModel ? settings.verifyModel(model) : localJson(settings.ollama, '/api/show', { model }))
          if (info.remote_model || info.remote_host || !info.model_info) throw failure(400, '仅支持本地模型')
        }
        // Reusing an old video should still appear among the recent/active jobs.
        const item = jobs.get(id)
        jobs.delete(id)
        jobs.set(id, item)
        await update(id, { kind: source === 'embedded' ? 'embedded' : source === 'ocr' ? 'ocr' : 'subtitles', language, model, ...display, ...(embedded ? { embedded } : {}), ...(ocr ? { ocr } : {}),
          state: 'queued', progress: 0, detail: source === 'embedded' ? '准备提取视频已有字幕…' : source === 'ocr' ? '准备在本机识别画面字幕…' : '准备生成本地中英字幕…' })
        void execute({ ...jobs.get(id), previousState: job.state }, path.join(root, id), settings)
        return get(id)
      } catch (error) { if (active === current) active = null; throw error }
    },
    async upload(request, value) {
      const { name, language = 'auto', model, mode = 'subtitles' } = value
      await initialize()
      if (active || lessonActive) throw failure(409, '本地模型正在处理其他任务，请等待完成')
      if (typeof name !== 'string' || name.length > 240 || /[\x00-\x1f/\\]/u.test(name) || !videoTypes.has(path.extname(name).toLowerCase())) throw failure(400, '请选择 MP4、MOV、M4V、WebM 或 MKV 视频')
      if (!['auto', 'zh', 'en'].includes(language)) throw failure(400, '原语言选项无效')
      if (!['preview', 'subtitles'].includes(mode)) throw failure(400, '视频导入选项无效')
      const display = displayOptions(value)
      const length = request.headers['content-length']
      const size = length === undefined ? null : Number(length)
      if (size !== null && (!/^\d+$/.test(length) || !Number.isSafeInteger(size) || size <= 0)) throw failure(400, '视频文件大小无效')
      const id = randomUUID(), directory = path.join(root, id)
      active = { id, cancelled: false }
      try {
        const settings = await config()
        if (mode === 'subtitles') {
          const readiness = await dependencies()
          if (!readiness.ready || !readiness.models.includes(model)) throw failure(503, '请先配置本地语音模型，并选择已经安装的本地翻译模型')
          const modelInfo = await (settings.verifyModel ? settings.verifyModel(model) : localJson(settings.ollama, '/api/show', { model }))
          if (modelInfo.remote_model || modelInfo.remote_host || !modelInfo.model_info) throw failure(400, '仅支持已安装的本地模型，不能使用在线模型')
        }
        await fs.mkdir(directory, { recursive: true })
        const input = `source${path.extname(name).toLowerCase()}`
        let received = 0
        // Keep backpressure all the way to disk; video size must not determine memory use.
        const counter = new Transform({ transform(chunk, _encoding, callback) {
          received += chunk.length
          callback(null, chunk)
        } })
        const onError = error => counter.destroy(error)
        const onClose = () => { if (!request.readableEnded) counter.destroy(failure(400, '视频导入已中断')) }
        request.once('error', onError)
        request.once('close', onClose)
        try {
          // Leave the HTTP request out of pipeline: a disk error must not destroy
          // its socket before the route can return the error message to the UI.
          await pipeline(request.pipe(counter), createUploadStream(path.join(directory, input), { flags: 'wx' }))
        } finally {
          request.unpipe(counter)
          request.off('error', onError)
          request.off('close', onClose)
          counter.destroy()
          if (!request.destroyed && !request.readableEnded) request.resume()
        }
        if (!received) throw failure(400, '视频文件为空')
        if (size !== null && received !== size) throw failure(400, '视频未完整导入，请重新选择视频')
        const job = { id, name, input, language, model: model || '', ...display, kind: mode === 'preview' ? 'prepare' : 'subtitles', createdAt: new Date().toISOString(), state: 'queued', progress: 0, detail: '视频已导入，准备在本机处理…' }
        jobs.set(id, job)
        await persist()
        void execute(job, directory, settings)
        return { ...job }
      } catch (error) {
        active = null
        jobs.delete(id)
        await fs.rm(directory, { recursive: true, force: true }).catch(() => {})
        if (error.code === 'ENOSPC') throw failure(507, '磁盘空间不足，请释放空间后重新导入视频')
        throw error
      }
    },
    async cancel(id) {
      const job = await get(id)
      if (active?.id !== id) return job
      active.cancelled = true
      active.cancel?.()
      await update(id, { ...(active.restore || { state: 'cancelled' }), detail: '已取消本地视频处理' })
      return get(id)
    },
    async artifact(id, name) {
      const job = await get(id)
      if (name === 'playback' || name === 'preview.mp4') {
        if (!job.playable && job.state !== 'complete') throw failure(404, '该视频尚不可播放')
        const playback = job.playback || { file: 'preview.mp4', contentType: 'video/mp4' }
        const file = playback.file === 'source' ? mediaSource(root, job) : path.join(root, id, 'preview.mp4')
        const info = await fs.lstat(file).catch(() => null)
        if (!info?.isFile()) throw failure(404, '本地视频文件已移走')
        return { file, size: info.size, contentType: playback.contentType,
          name: `${path.basename(job.name, path.extname(job.name))}-播放副本${playback.contentType === 'video/webm' ? '.webm' : '.mp4'}` }
      }
      const available = name === 'edited.mp4' ? job.editedAvailable : name === 'preview.mp4' ? job.playable || job.state === 'complete'
        : job.state === 'complete' && (name !== 'subtitled.mp4' || job.embedSubtitles !== false)
      if (!outputs.has(name) || !available) throw failure(404, '该视频或字幕文件尚不可用')
      const file = path.join(root, id, name)
      const info = await fs.lstat(file).catch(() => null)
      if (!info?.isFile()) throw failure(404, '本地视频或字幕文件已移走')
      return { file, size: info.size, name: path.basename(job.name, path.extname(job.name)) + (name === 'subtitled.mp4' ? '-中英字幕.mp4' : name === 'edited.mp4' ? '-音轨处理.mp4' : `-${name}`) }
    },
    close() { lifetime.abort(); if (active) { active.cancelled = true; active.cancel?.() } }
  }
}

export function videoByteRange(header, size) {
  if (!header) return null
  const parts = /^bytes=(\d*)-(\d*)$/.exec(header)
  if (!parts || (!parts[1] && !parts[2])) throw failure(416, '视频字节范围无效')
  const start = parts[1] ? Number(parts[1]) : Math.max(0, size - Number(parts[2]))
  const end = parts[1] && parts[2] ? Math.min(Number(parts[2]), size - 1) : size - 1
  if (!Number.isSafeInteger(start) || !Number.isSafeInteger(end) || start < 0 || start > end || start >= size) throw failure(416, '视频字节范围越界')
  return { start, end }
}

export function videoSubtitlesPlugin({ service = createSubtitleService() } = {}) {
  return {
    name: 'local-video-subtitles',
    configureServer(server) {
      // Node's default whole-request timeout can cut off a large local video upload.
      // Header timeouts remain enabled; the UI can cancel an upload at any point.
      if (server.httpServer) server.httpServer.requestTimeout = 0
      server.httpServer?.once('close', () => service.close())
      server.middlewares.use('/__learn-site/video-subtitles', async (request, response) => {
        const json = (status, body) => { response.statusCode = status; response.setHeader('Content-Type', 'application/json; charset=utf-8'); response.end(JSON.stringify(body)) }
        response.setHeader('Cache-Control', 'no-store')
        response.setHeader('X-Content-Type-Options', 'nosniff')
        try {
          const url = new URL(request.url, 'http://localhost')
          if (request.method === 'GET' && url.pathname === '/dependencies') return json(200, await service.dependencies())
          if (request.method === 'GET' && url.pathname === '/jobs') return json(200, await service.list())
          if (request.method === 'GET' && url.pathname === '/config') return json(200, await service.settings())
          const transcript = /^\/jobs\/([^/]+)\/transcript$/.exec(url.pathname)
          if (request.method === 'GET' && transcript) return json(200, await service.transcript(transcript[1]))
          const media = /^\/jobs\/([^/]+)\/media$/.exec(url.pathname)
          if (request.method === 'GET' && media) return json(200, await service.media(media[1]))
          if (request.method === 'POST') {
            // Require a non-simple content type; cross-site form posts cannot start a local model job.
            const expected = url.pathname === '/jobs' ? 'application/octet-stream' : 'application/json'
            if (String(request.headers['content-type'] || '').split(';')[0] !== expected) throw failure(415, `只接受 ${expected}`)
            if (request.headers.origin && new URL(request.headers.origin).host !== request.headers.host) throw failure(403, '只允许本站点提交本地视频任务')
            if (url.pathname === '/jobs') return json(201, await service.upload(request, Object.fromEntries(url.searchParams)))
            const analysis = /^\/jobs\/([^/]+)\/segments\/(\d+)\/analysis$/.exec(url.pathname)
            const edit = /^\/jobs\/([^/]+)\/(audio|display|prepare|retry)$/.exec(url.pathname)
            if (url.pathname === '/config' || /^\/jobs\/[^/]+\/start$/.test(url.pathname) || analysis || edit) {
              const chunks = []
              let bytes = 0
              for await (const chunk of request) {
                const data = Buffer.from(chunk)
                bytes += data.length
                if (bytes > 16384) throw failure(413, '本地配置内容过大')
                chunks.push(data)
              }
              const body = JSON.parse(Buffer.concat(chunks).toString('utf8'))
              if (url.pathname === '/config') return json(200, await service.settings(body))
              if (analysis) return json(200, await service.analyze(analysis[1], Number(analysis[2]), body))
              if (edit) return json(200, await service[edit[2]](edit[1], body))
              return json(200, await service.start(url.pathname.split('/')[2], body))
            }
            const cancel = /^\/jobs\/([^/]+)\/cancel$/.exec(url.pathname)
            if (cancel) { request.resume(); return json(200, await service.cancel(cancel[1])) }
          }
          if (['GET', 'HEAD'].includes(request.method)) {
            const item = /^\/jobs\/([^/]+)$/.exec(url.pathname)
            if (item) return json(200, await service.get(item[1]))
            const artifact = /^\/jobs\/([^/]+)\/files\/([^/]+)$/.exec(url.pathname)
            if (artifact) {
              const file = await service.artifact(artifact[1], artifact[2])
              let range
              try { range = videoByteRange(request.headers.range, file.size) } catch (error) {
                response.setHeader('Content-Range', `bytes */${file.size}`)
                throw error
              }
              response.statusCode = range ? 206 : 200
              response.setHeader('Accept-Ranges', 'bytes')
              response.setHeader('Content-Type', file.contentType || (artifact[2].endsWith('.mp4') ? 'video/mp4' : artifact[2].endsWith('.json') ? 'application/json; charset=utf-8' : artifact[2].endsWith('.vtt') ? 'text/vtt; charset=utf-8' : 'application/x-subrip; charset=utf-8'))
              if (range) response.setHeader('Content-Range', `bytes ${range.start}-${range.end}/${file.size}`)
              response.setHeader('Content-Length', range ? range.end - range.start + 1 : file.size)
              if (url.searchParams.has('download')) response.setHeader('Content-Disposition', `attachment; filename*=UTF-8''${encodeURIComponent(file.name).replace(/[!'()*]/g, char => '%' + char.charCodeAt(0).toString(16))}`)
              if (request.method === 'HEAD') return response.end()
              const stream = createReadStream(file.file, range || {})
              response.once('close', () => stream.destroy())
              stream.on('error', () => response.destroy())
              stream.pipe(response)
              return
            }
          }
          json(404, { error: '找不到视频字幕接口' })
        } catch (error) {
          if (!response.headersSent && !response.destroyed) json(error.status || 400, { error: error.message })
        }
      })
    }
  }
}
