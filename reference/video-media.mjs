import { execFile } from 'node:child_process'
import path from 'node:path'
import { promisify } from 'node:util'
import fs from 'node:fs/promises'

const run = promisify(execFile)
const textSubtitles = new Set(['subrip', 'srt', 'mov_text', 'ass', 'ssa', 'webvtt', 'text', 'ttml'])
const failure = message => Object.assign(new Error(message), { status: 400 })
const label = value => typeof value === 'string' ? value.replace(/[\x00-\x1f]/g, ' ').slice(0, 200) : ''

export async function probeVideoMedia(source, settings) {
  const { stdout } = await run(settings.ffprobe || 'ffprobe', ['-v', 'error', '-protocol_whitelist', 'file,pipe',
    '-show_streams', '-show_format', '-of', 'json', source], { timeout: 15000, maxBuffer: 2 * 1024 * 1024 })
  const info = JSON.parse(stdout)
  const tracks = type => (info.streams || []).filter(stream => stream.codec_type === type).map((stream, index) => ({
    index, codec: label(stream.codec_name), language: label(stream.tags?.language || 'und'),
    title: label(stream.tags?.title || stream.tags?.handler_name),
    ...(type === 'audio' ? { channels: stream.channels || 0, layout: label(stream.channel_layout) }
      : { extractable: textSubtitles.has(stream.codec_name) })
  }))
  const visionAvailable = process.platform === 'darwin' && await fs.access('/usr/bin/swift').then(() => true, () => false)
  let ocrLanguages = []
  try {
    const { stdout } = await run('tesseract', ['--list-langs'], { timeout: 10000, maxBuffer: 65536 })
    ocrLanguages = stdout.split(/\r?\n/).map(value => value.trim()).filter(value => ['eng', 'chi_sim', 'chi_tra'].includes(value))
  } catch {}
  return { audio: tracks('audio'), subtitles: tracks('subtitle'), duration: Number(info.format?.duration) || 0,
    ocrAvailable: visionAvailable || ocrLanguages.length > 0, visionAvailable, ocrLanguages }
}

export function audioSelection(value, media) {
  if (!value || !Array.isArray(value.keep) || value.keep.length > 64 || new Set(value.keep).size !== value.keep.length ||
    value.keep.some(index => !Number.isSafeInteger(index) || !media.audio.some(track => track.index === index))) throw failure('请选择有效的保留音轨')
  const selected = value.keep.length ? value.selected : null
  if (value.keep.length && (!Number.isSafeInteger(selected) || !value.keep.includes(selected))) throw failure('播放和识别音轨必须属于保留音轨')
  const channel = value.channel || 'all'
  if (!['all', 'left', 'right'].includes(channel)) throw failure('声道选项无效')
  if (channel !== 'all' && (!value.keep.length || media.audio.find(track => track.index === selected)?.channels !== 2)) throw failure('只保留左/右声道需要选择一条双声道音轨')
  return { keep: [...value.keep], selected, channel }
}

export function embeddedSelection(value, media) {
  if (!value || !Number.isSafeInteger(value.track) || !media.subtitles.some(track => track.index === value.track && track.extractable)) throw failure('请选择可提取的文字字幕轨道；图像字幕需要 OCR')
  const companion = value.companion ?? null
  if (companion !== null && (companion === value.track || !Number.isSafeInteger(companion) || !media.subtitles.some(track => track.index === companion && track.extractable))) throw failure('另一语言字幕必须是不同的文字字幕轨道')
  let language = value.language || 'auto'
  if (!['auto', 'en', 'zh', 'bilingual'].includes(language)) throw failure('字幕原语言选项无效')
  if (language === 'auto') {
    const tag = media.subtitles.find(track => track.index === value.track).language.toLowerCase()
    language = /^(en|eng)(-|$)/.test(tag) ? 'en' : /^(zh|zho|chi)(-|$)/.test(tag) ? 'zh' : 'auto'
  }
  if (companion !== null && !['en', 'zh'].includes(language)) throw failure('使用另一语言字幕时，请明确主字幕是中文还是英文')
  if (language === 'bilingual' && companion !== null) throw failure('同轨中英字幕无需选择另一条字幕')
  return { track: value.track, companion, language }
}

export function ocrSelection(value = {}, media) {
  if (!media.ocrAvailable) throw failure('画面字幕 OCR 需要 Mac 的 Command Line Tools（swift），或已安装语言包的本地 Tesseract')
  const { language = 'auto', interval = 0.5, crop = 0.35 } = value
  if (!['auto', 'en', 'zh', 'bilingual'].includes(language) || !Number.isFinite(interval) || interval < 0.2 || interval > 2 ||
    !Number.isFinite(crop) || crop < 0.1 || crop > 1) throw failure('OCR 语言、采样间隔或画面范围无效')
  return { language, interval, crop }
}

export const mediaSource = (root, job) => {
  if (typeof job.id !== 'string' || !/^[\w-]+$/.test(job.id) || typeof job.input !== 'string' || !/^source\.(?:mp4|mov|m4v|webm|mkv)$/.test(job.input)) throw failure('原视频文件引用无效')
  return path.join(root, job.id, job.input)
}
