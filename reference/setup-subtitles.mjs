import { spawn } from 'node:child_process'
import { closeSync, constants, openSync } from 'node:fs'
import fs from 'node:fs/promises'
import path from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { parseArgs } from 'node:util'
import { localOllamaUrl, subtitleDependencies } from './video-subtitles.mjs'
import { loadSubtitleConfig, saveSubtitleConfig, validateSubtitleConfig } from './video-subtitle-config.mjs'

const siteRoot = fileURLToPath(new URL('../', import.meta.url))
export const DEFAULT_HF_ENDPOINT = 'https://hf-mirror.com'
export const DEFAULT_PIP_INDEX = 'https://pypi.tuna.tsinghua.edu.cn/simple'
export const DEFAULT_TRANSLATION_MODEL = 'gemma3:12b'
export const WHISPER_REPOSITORIES = {
  small: 'Systran/faster-whisper-small',
  medium: 'Systran/faster-whisper-medium'
}
const requiredModelFiles = ['model.bin', 'config.json', 'tokenizer.json']
const pause = ms => new Promise(resolve => setTimeout(resolve, ms))

// This code runs only in the installer. The video worker always stays in offline mode.
export const DOWNLOAD_WHISPER = String.raw`
import os, sys
os.environ['HF_HUB_OFFLINE'] = '0'
os.environ['HF_HUB_DISABLE_TELEMETRY'] = '1'
from huggingface_hub import snapshot_download
snapshot_download(repo_id=sys.argv[1], local_dir=sys.argv[2], max_workers=2,
                  allow_patterns=['model.bin', 'config.json', 'tokenizer.json', 'vocabulary.*', 'preprocessor_config.json'])
`
export const VERIFY_WHISPER = String.raw`
import os, sys
os.environ['HF_HUB_OFFLINE'] = '1'
os.environ['TRANSFORMERS_OFFLINE'] = '1'
from faster_whisper import WhisperModel
WhisperModel(sys.argv[1], device='cpu', compute_type='int8', local_files_only=True)
print('Whisper 本地模型加载成功')
`
const CHECK_RUNTIME = "import faster_whisper, huggingface_hub; from importlib.metadata import version; v = version('faster-whisper').split('.'); assert (1, 1) <= tuple(map(int, v[:2])) < (2, 0)"

export function parseSetupArgs(args = process.argv.slice(2)) {
  const { values } = parseArgs({ args, options: {
    check: { type: 'boolean' }, start: { type: 'boolean' }, 'dry-run': { type: 'boolean' },
    offline: { type: 'boolean' }, help: { type: 'boolean' },
    wheels: { type: 'string' }, 'whisper-dir': { type: 'string' }, 'whisper-model': { type: 'string' },
    'translation-model': { type: 'string' }, python: { type: 'string' },
    ffmpeg: { type: 'string' }, ffprobe: { type: 'string' }, 'pip-index': { type: 'string' }
  } })
  if (values['whisper-model'] && !Object.hasOwn(WHISPER_REPOSITORIES, values['whisper-model'])) throw new Error('--whisper-model 只支持 small 或 medium')
  if (values['whisper-model'] && values['whisper-dir']) throw new Error('--whisper-model 与 --whisper-dir 请选择一个')
  if (values.check && values.start) throw new Error('--check 与 --start 请选择一个')
  if (values['translation-model']) validateSubtitleConfig({ translationModel: values['translation-model'] })
  if (values['pip-index']) {
    const url = new URL(values['pip-index'])
    if (url.protocol !== 'https:' || url.username || url.password) throw new Error('--pip-index 请使用不含凭据的 HTTPS 地址')
  }
  return values
}

export async function findExecutable(command, env = process.env) {
  const candidates = path.isAbsolute(command) ? [command] : [
    ...(env.PATH || '').split(path.delimiter).filter(Boolean).map(directory => path.join(directory, command)),
    path.join('/opt/homebrew/bin', command), path.join('/usr/local/bin', command)
  ]
  for (const file of new Set(candidates)) {
    if (await fs.access(file, constants.X_OK).then(() => true, () => false)) return file
  }
  return null
}

export function runCommand(file, args, { cwd = siteRoot, env = process.env, quiet = false, timeout = 0 } = {}) {
  return new Promise((resolve, reject) => {
    const child = spawn(file, args, {
      cwd, stdio: quiet ? ['ignore', 'ignore', 'pipe'] : 'inherit',
      env: { ...env, PIP_DISABLE_PIP_VERSION_CHECK: '1' }, windowsHide: true,
      timeout, killSignal: 'SIGKILL'
    })
    let detail = ''
    child.stderr?.on('data', chunk => { detail = (detail + chunk).slice(-2000) })
    child.once('error', reject)
    child.once('close', (code, signal) => code === 0 ? resolve() : reject(new Error(`${path.basename(file)} 执行失败（${code ?? signal}）${detail ? '\n' + detail : ''}`)))
  })
}

export async function ollamaJson(base, endpoint, body, timeout = 10000) {
  const response = await fetch(`${localOllamaUrl(base)}${endpoint}`, {
    method: body ? 'POST' : 'GET', redirect: 'error', signal: AbortSignal.timeout(timeout),
    headers: body ? { 'Content-Type': 'application/json' } : undefined,
    body: body ? JSON.stringify(body) : undefined
  })
  if (!response.ok) throw new Error(`本机 Ollama 返回 ${response.status}`)
  return response.json()
}

export async function startLocalOllama(executable, base, root, env = process.env) {
  const log = path.join(root, 'videos', 'ollama.log')
  await fs.mkdir(path.dirname(log), { recursive: true })
  const fd = openSync(log, 'a', 0o600)
  let child
  try {
    child = spawn(executable, ['serve'], {
      cwd: root, detached: true, stdio: ['ignore', fd, fd],
      env: { ...env, OLLAMA_HOST: localOllamaUrl(base), OLLAMA_NO_CLOUD: '1' }
    })
    await new Promise((resolve, reject) => { child.once('spawn', resolve); child.once('error', reject) })
    child.unref()
  } finally { closeSync(fd) }
  for (let attempt = 0; attempt < 80; attempt++) {
    if (child.exitCode !== null) break
    try { await ollamaJson(base, '/api/tags', undefined, 1000); return } catch {}
    await pause(500)
  }
  if (child.exitCode === null) child.kill('SIGTERM')
  throw new Error(`本机 Ollama 未能启动，请查看 ${log}`)
}

async function modelFilesPresent(directory) {
  if (!directory) return false
  const entries = await Promise.all(requiredModelFiles.map(file => fs.stat(path.join(directory, file)).catch(() => null)))
  return entries.every(entry => entry?.isFile() && entry.size > 0)
}

function report(result, log) {
  for (const item of result.checks) log(`${item.ok ? '已就绪' : '待配置'}：${item.label}${item.ok ? '' : ` — ${item.detail}`}`)
  if (result.models.length) log(`本地翻译模型：${result.models.join('、')}`)
}

export async function setupSubtitles(options = {}, overrides = {}) {
  const root = overrides.root || siteRoot
  const env = overrides.env || process.env
  const platform = overrides.platform || process.platform
  const log = overrides.log || console.log
  const find = overrides.find || (command => findExecutable(command, env))
  const run = overrides.run || ((file, args, extra) => runCommand(file, args, { cwd: root, env, ...extra }))
  const json = overrides.json || ollamaJson
  const start = overrides.start || ((executable, base) => startLocalOllama(executable, base, root, env))
  const save = overrides.save || saveSubtitleConfig
  const dependencies = overrides.dependencies || subtitleDependencies
  if (options.check) {
    const result = await dependencies()
    report(result, log)
    return result
  }
  const current = await (overrides.load || loadSubtitleConfig)()

  const base = localOllamaUrl(current.ollama)
  const model = options['translation-model'] || current.translationModel || DEFAULT_TRANSLATION_MODEL
  validateSubtitleConfig({ translationModel: model })
  const size = options['whisper-model'] || 'medium'
  const pipIndex = options['pip-index'] || DEFAULT_PIP_INDEX
  const downloadEnv = {
    ...env, HF_ENDPOINT: env.HF_ENDPOINT || DEFAULT_HF_ENDPOINT,
    HF_HUB_OFFLINE: '0', HF_HUB_DISABLE_TELEMETRY: '1',
    HF_HUB_ETAG_TIMEOUT: env.HF_HUB_ETAG_TIMEOUT || '60',
    HF_HUB_DOWNLOAD_TIMEOUT: env.HF_HUB_DOWNLOAD_TIMEOUT || '120',
    HF_HUB_DISABLE_XET: env.HF_HUB_DISABLE_XET || '1'
  }
  const explicitDirectory = Boolean(options['whisper-dir'])
  const whisper = explicitDirectory ? path.resolve(options['whisper-dir'])
    : !options['whisper-model'] && current.whisper ? current.whisper
      : path.join(root, 'videos', 'models', `faster-whisper-${size}`)
  const environment = path.join(root, '.venv-subtitles')
  const python = path.join(environment, platform === 'win32' ? 'Scripts/python.exe' : 'bin/python')
  let ffmpeg = await find(options.ffmpeg || current.ffmpeg || 'ffmpeg')
  let ffprobe = await find(options.ffprobe || current.ffprobe || 'ffprobe')
  let ollama = await find('ollama')
  let bootstrap = await find(options.python || current.python || 'python3')
  const brew = await find('brew')

  if (options['dry-run']) {
    log('预览安装步骤，不下载、不安装、不启动服务、不修改配置。')
    log(`1. 检查 FFmpeg、ffprobe、Python、Ollama；${options.offline ? '不安装系统软件' : '缺失时通过 macOS Homebrew 安装'}。`)
    log(`2. 准备 Python 环境：${python}${options.offline ? '（离线 wheels）' : ''}`)
    log(`3. ${options.offline || explicitDirectory ? '检查本地' : '检查并在缺失时下载'} Whisper ${size}：${whisper}`)
    if (!options.offline) {
      log(`Python 软件源：${pipIndex}`)
      if (!explicitDirectory) log(`Whisper 下载源：${downloadEnv.HF_ENDPOINT}`)
    }
    log(`4. 启动或复用本机 Ollama：${base}`)
    log(`5. ${options.offline ? '检查已安装的' : '检查并在缺失时下载'}翻译模型：${model}`)
    log(`6. 验证模型并保存 ${path.join(root, 'videos', 'config.json')}`)
    return { ready: false, dryRun: true }
  }

  if (options.start) {
    try { await json(base, '/api/tags') } catch {
      if (!ollama) throw new Error('尚未安装 Ollama，请先运行 npm run setup:subtitles')
      await start(ollama, base)
    }
    const result = await dependencies()
    report(result, log)
    return result
  }

  log(`本地字幕安装：Whisper ${size} + ${model}`)
  log(options.offline ? '离线安装：不访问软件源或模型下载站点。' : '首次准备需要联网下载软件和模型；视频识别与翻译只在本机进行。')
  let brewFailure
  if (options.offline) {
    if (!ffmpeg || !ffprobe || !bootstrap) throw new Error('离线模式需要事先安装 Python、FFmpeg 和 ffprobe')
  } else {
    const missing = [...(!ffmpeg || !ffprobe ? ['ffmpeg'] : []), ...(!ollama ? ['ollama'] : []), ...(!bootstrap ? ['python@3.11'] : [])]
    if (missing.length) {
      if (platform !== 'darwin' || !brew) throw new Error(`自动安装系统工具需要 macOS 和 Homebrew；当前缺少 ${missing.join('、')}。其他系统可手动准备后重试。`)
      log(`[1/6] 安装缺失的系统工具：${missing.join('、')}`)
      try {
        await run(brew, ['install', ...missing], {
          env: { ...env, HOMEBREW_NO_AUTO_UPDATE: '1', HOMEBREW_NO_INSTALL_CLEANUP: '1' }
        })
      } catch (error) {
        // Homebrew can finish installation but fail during a later step. Check the tools before deciding.
        brewFailure = error
      }
      ffmpeg ||= await find(options.ffmpeg || current.ffmpeg || 'ffmpeg') || await find('ffmpeg')
      ffprobe ||= await find(options.ffprobe || current.ffprobe || 'ffprobe') || await find('ffprobe')
      ollama = await find('ollama')
      bootstrap ||= await find('python3.11') || await find('python3')
    } else log('[1/6] 系统工具已安装，复用现有版本')
  }
  const unavailable = [!ffmpeg && 'FFmpeg', !ffprobe && 'ffprobe', !bootstrap && 'Python', !options.offline && !ollama && 'Ollama'].filter(Boolean)
  const brewDetail = brewFailure ? `\nHomebrew 原始错误：${brewFailure.message}` : ''
  if (unavailable.length) throw new Error(`系统工具未安装成功：${unavailable.join('、')}，请检查安装日志和命令路径。${brewDetail}`)
  const probes = [
    { label: 'FFmpeg', file: ffmpeg, args: ['-version'] },
    { label: 'ffprobe', file: ffprobe, args: ['-version'] },
    { label: 'Python', file: bootstrap, args: ['-c', "import sys; assert sys.version_info >= (3, 9), '需要 Python 3.9 或更高版本'"] },
    ...(ollama ? [{ label: 'Ollama', file: ollama, args: ['--help'] }] : [])
  ]
  const results = await Promise.allSettled(probes.map(probe => run(probe.file, probe.args, { quiet: true, timeout: 15000 })))
  const failures = results.flatMap((result, index) => result.status === 'rejected'
    ? [`${probes[index].label}（${probes[index].file}）：${result.reason.message}`] : [])
  if (failures.length) throw new Error(`系统工具无法运行：\n${failures.join('\n')}${brewDetail}`)
  if (brewFailure) log('Homebrew 返回了非零状态，但所需系统工具均已通过运行检查，继续安装。')

  log('[2/6] 准备独立的 faster-whisper 运行环境')
  if (!await find(python)) await run(bootstrap, ['-m', 'venv', environment])
  let runtime = true
  try { await run(python, ['-c', CHECK_RUNTIME], { quiet: true }) } catch { runtime = false }
  if (!runtime) {
    const args = ['-m', 'pip', 'install', '--retries', '1', '--timeout', '20']
    if (options.offline) args.push('--no-index')
    else {
      log(`Python 软件源：${pipIndex}`)
      args.push('--index-url', pipIndex)
    }
    if (options.wheels) args.push('--find-links', path.resolve(options.wheels))
    await run(python, [...args, '-r', path.join(root, 'scripts', 'video-subtitles', 'requirements.txt')])
    await run(python, ['-c', CHECK_RUNTIME], { quiet: true })
  } else log('语音运行库已就绪，跳过安装')

  log(`[3/6] 准备 Whisper 模型：${whisper}`)
  if (!await modelFilesPresent(whisper)) {
    if (options.offline || explicitDirectory || (!options['whisper-model'] && current.whisper)) {
      throw new Error(`本地语音模型目录不完整：${whisper}。可移入完整文件，或使用 --whisper-model medium 下载到项目目录。`)
    }
    await fs.mkdir(whisper, { recursive: true })
    log(`Whisper 下载源：${downloadEnv.HF_ENDPOINT}`)
    try {
      await run(python, ['-c', DOWNLOAD_WHISPER, WHISPER_REPOSITORIES[size], whisper], { env: downloadEnv })
    } catch (error) {
      throw new Error(`Whisper 下载失败（下载源：${downloadEnv.HF_ENDPOINT}），已有下载缓存保留，重新运行可继续。\n${error.message}`, { cause: error })
    }
    if (!await modelFilesPresent(whisper)) throw new Error('Whisper 下载未完成，重新运行脚本可继续下载')
  } else log('Whisper 文件已存在，跳过下载')
  await run(python, ['-c', VERIFY_WHISPER, whisper])

  log(`[4/6] 连接本机 Ollama：${base}`)
  let tags
  try { tags = await json(base, '/api/tags') } catch {
    if (!ollama) throw new Error('本机 Ollama 未启动，请先安装或运行 npm run start:subtitles')
    await start(ollama, base)
    tags = await json(base, '/api/tags')
  }

  log(`[5/6] 准备本地翻译模型：${model}`)
  if (!(tags.models || []).some(item => item.name === model && !item.remote_model && !item.remote_host)) {
    if (options.offline) throw new Error(`本机尚未安装 ${model}；离线模式不会下载翻译模型`)
    if (!ollama) throw new Error('缺少 Ollama 命令，无法下载翻译模型')
    await run(ollama, ['pull', model], { env: { ...env, OLLAMA_HOST: base, OLLAMA_NO_CLOUD: '1' } })
  } else log('翻译模型已安装，跳过下载')
  const info = await json(base, '/api/show', { model })
  if (info.remote_model || info.remote_host || !info.model_info || !Object.keys(info.model_info).length) throw new Error('翻译模型必须完整安装在本机，不能使用云端模型')

  log('[6/6] 验证本地翻译并保存 learn-site 配置')
  const response = await json(base, '/api/chat', {
    model, stream: false, keep_alive: 0,
    messages: [{ role: 'user', content: 'Translate "Local video subtitles" into Simplified Chinese and English. Return a JSON object with nonempty zh and en strings.' }],
    format: { type: 'object', properties: { zh: { type: 'string' }, en: { type: 'string' } }, required: ['zh', 'en'] },
    options: { temperature: 0, num_ctx: 4096, num_predict: 160 }
  }, 180000)
  let translated
  try { translated = JSON.parse(response.message?.content) } catch {}
  if (!translated || typeof translated.zh !== 'string' || !translated.zh.trim() || typeof translated.en !== 'string' || !translated.en.trim()) throw new Error('本地翻译验证失败：模型未返回有效的结构化双语结果')
  await save({ ...current, python, whisper, ffmpeg, ffprobe, ollama: base, device: 'cpu', translationModel: model })
  const result = await dependencies()
  report(result, log)
  if (!result.ready || !result.models.includes(model)) throw new Error('配置已保存，但最终检测未全部通过，请运行 npm run check:subtitles 查看')
  log('安装完成。运行 npm run dev，在笔记输入 /video 即可使用。')
  log('Ollama 本次已启动；重启电脑后运行 npm run start:subtitles 即可恢复本地服务。')
  return result
}

async function main() {
  try {
    const options = parseSetupArgs()
    if (options.help) {
      console.log('npm run setup:subtitles：自动准备 FFmpeg、Ollama、faster-whisper、Whisper medium、Google Gemma 3 12B 量化模型。')
      console.log('npm run switch:subtitles:gemma：复用现有语音环境，下载并验证 Gemma 3 12B，成功后将翻译和解析的默认模型切换为 Gemma。')
      console.log('选项：--dry-run | --check | --start | --offline --wheels /本地/wheels --whisper-dir /本地模型')
      console.log('可选：--whisper-model small|medium --translation-model 本地模型名 --pip-index HTTPS地址')
      return
    }
    const result = await setupSubtitles(options)
    if (!options['dry-run'] && !result.ready) process.exitCode = 1
  } catch (error) {
    console.error(`本地字幕安装未完成：${error.message}`)
    console.error('修复网络或缺失依赖后重新运行 npm run setup:subtitles；已有模型和下载缓存会保留。')
    console.error('离线方式：npm run setup:subtitles -- --offline --wheels /本地/wheels --whisper-dir /本地/faster-whisper模型')
    process.exitCode = 1
  }
}

if (process.argv[1] && pathToFileURL(path.resolve(process.argv[1])).href === import.meta.url) await main()
