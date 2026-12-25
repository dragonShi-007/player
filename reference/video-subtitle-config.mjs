import fs from 'node:fs/promises'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

export const SUBTITLE_CONFIG_FILE = fileURLToPath(new URL('../videos/config.json', import.meta.url))
const siteRoot = fileURLToPath(new URL('../', import.meta.url))
const keys = ['python', 'whisper', 'ollama', 'ffmpeg', 'ffprobe', 'device', 'translationModel']
const failure = message => Object.assign(new Error(message), { status: 400 })
export function validateSubtitleConfig(value) {
  if (!value || typeof value !== 'object' || Array.isArray(value)) throw failure('本地模型配置格式无效')
  const saved = {}
  for (const key of keys) {
    if (value[key] === undefined) continue
    if (typeof value[key] !== 'string' || value[key].length > 2048 || /[\x00-\x1f]/u.test(value[key])) throw failure('本地模型配置包含无效路径')
    saved[key] = value[key].trim()
  }
  if (saved.whisper && !path.isAbsolute(saved.whisper)) throw failure('语音模型目录必须是本机绝对路径')
  for (const key of ['python', 'ffmpeg', 'ffprobe']) {
    if (saved[key] && !path.isAbsolute(saved[key]) && !/^[\w.+-]+$/.test(saved[key])) throw failure('可执行文件请填写命令名或绝对路径')
  }
  if (saved.device && !['cpu', 'cuda'].includes(saved.device)) throw failure('计算设备只支持 cpu 或 cuda')
  if (saved.translationModel && (!/^[A-Za-z0-9][A-Za-z0-9._:/-]{0,199}$/.test(saved.translationModel) || /cloud/i.test(saved.translationModel))) throw failure('默认翻译模型必须是本地模型名，不能使用云端模型')
  if (saved.ollama) {
    let url
    try { url = new URL(saved.ollama) } catch { throw failure('本地翻译服务地址无效') }
    if (url.protocol !== 'http:' || !['127.0.0.1', '[::1]'].includes(url.hostname) || url.username || url.password || url.pathname !== '/' || url.search || url.hash) throw failure('本地翻译只允许数字回环地址')
    saved.ollama = url.origin
  }
  return saved
}

export async function loadSubtitleConfig({ file = SUBTITLE_CONFIG_FILE, env = process.env } = {}) {
  let saved = {}
  try { saved = validateSubtitleConfig(JSON.parse(await fs.readFile(file, 'utf8'))) } catch (error) {
    if (error.code !== 'ENOENT') throw error
  }
  const localPython = path.join(siteRoot, '.venv-subtitles', process.platform === 'win32' ? 'Scripts/python.exe' : 'bin/python')
  const python = await fs.access(localPython).then(() => localPython, () => 'python3')
  return validateSubtitleConfig({
    python: env.SUBTITLE_PYTHON || saved.python || python,
    whisper: env.SUBTITLE_WHISPER_MODEL || saved.whisper || '',
    ollama: env.SUBTITLE_OLLAMA_URL || saved.ollama || 'http://127.0.0.1:11434',
    ffmpeg: env.SUBTITLE_FFMPEG || saved.ffmpeg || 'ffmpeg',
    ffprobe: env.SUBTITLE_FFPROBE || saved.ffprobe || 'ffprobe',
    device: env.SUBTITLE_DEVICE || saved.device || 'cpu',
    ...((env.SUBTITLE_TRANSLATION_MODEL || saved.translationModel) ? { translationModel: env.SUBTITLE_TRANSLATION_MODEL || saved.translationModel } : {})
  })
}

export async function saveSubtitleConfig(value, file = SUBTITLE_CONFIG_FILE) {
  const saved = validateSubtitleConfig(value)
  await fs.mkdir(path.dirname(file), { recursive: true })
  const temporary = `${file}.tmp`
  await fs.writeFile(temporary, JSON.stringify(saved, null, 2) + '\n')
  await fs.rename(temporary, file)
  return saved
}
