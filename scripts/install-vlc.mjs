import { createHash, randomUUID } from 'node:crypto'
import { spawnSync } from 'node:child_process'
import { createWriteStream, existsSync } from 'node:fs'
import { cp, mkdir, mkdtemp, readFile, readdir, rename, rm, stat, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join, relative, resolve } from 'node:path'
import { pipeline } from 'node:stream/promises'
import { setTimeout as sleep } from 'node:timers/promises'
import { pathToFileURL } from 'node:url'

const origin = 'https://get.videolan.org/vlc/last'
const runtime = resolve('src-tauri/runtime')
const destination = join(runtime, 'vlc')
const supported = process.platform === 'win32' && process.arch === 'x64'
  ? { platform: 'windows', architecture: 'x64', directory: 'win64', suffix: /vlc-(\d+\.\d+\.\d+)-win64\.zip$/i }
  : process.platform === 'darwin' && ['arm64', 'x64'].includes(process.arch)
    ? {
        platform: 'macos',
        architecture: process.arch === 'arm64' ? 'arm64' : 'intel64',
        directory: 'macosx',
        suffix: process.arch === 'arm64'
          ? /vlc-(\d+\.\d+\.\d+)-arm64\.dmg$/i
          : /vlc-(\d+\.\d+\.\d+)-intel64\.dmg$/i
      }
    : null

function fail(message) {
  throw new Error(`LibVLC 运行库准备失败：${message}`)
}

export async function request(url, consume, timeout = 120_000) {
  for (let attempt = 0; attempt < 3; attempt++) {
    try {
      const response = await fetch(url, { signal: AbortSignal.timeout(timeout) })
      if (response.ok) return await consume(response)
      await response.body?.cancel()
      const error = new Error(`官方源返回 HTTP ${response.status}`)
      error.retryable = [408, 429, 500, 502, 503, 504].includes(response.status)
      throw error
    } catch (error) {
      const transient = error.retryable || error.name === 'TimeoutError' || error instanceof TypeError
      if (!transient || attempt === 2) fail(`${error.message}（${url}）`)
      console.warn(`下载中断，准备第 ${attempt + 1} 次重试：${url}`)
      await sleep(1000 * 2 ** attempt)
    }
  }
}

async function listing() {
  if (!supported) fail('仅支持 Windows x64、macOS Intel 和 macOS Apple Silicon')
  const directory = `${origin}/${supported.directory}/`
  const html = await request(directory, response => response.text())
  const filenames = [...html.matchAll(/href=["']([^"']+)["']/gi)]
    .map(match => decodeURIComponent(match[1].split('/').pop().split('?')[0]))
    .filter(name => supported.suffix.test(name))
  const candidates = filenames.map(name => ({
    name,
    version: name.match(supported.suffix)?.[1],
    url: new URL(name, directory).toString()
  })).filter(item => item.version?.startsWith('3.'))
  candidates.sort((left, right) => {
    const a = left.version.split('.').map(Number)
    const b = right.version.split('.').map(Number)
    return b[0] - a[0] || b[1] - a[1] || b[2] - a[2]
  })
  if (!candidates.length) {
    fail(`官方目录没有找到 VLC 3.x 的 ${supported.platform} ${supported.architecture} 可提取安装包；未回退到其他架构。请检查 ${directory}`)
  }
  return candidates[0]
}

async function download(url, target) {
  await request(url, async response => {
    if (!response.body) fail(`下载源没有返回文件内容：${url}`)
    // Each attempt overwrites the incomplete file in our private temporary directory.
    await pipeline(response.body, createWriteStream(target))
  })
}

async function checksum(url) {
  let text
  let source
  for (const extension of ['.sha256', '.sha256sum']) {
    const candidate = `${url}${extension}`
    try {
      text = await request(candidate, response => response.text(), 30_000)
      source = candidate
      break
    } catch {}
  }
  if (!text) fail(`官方源没有提供安装包 SHA-256：${url}`)
  const expected = text.match(/\b([a-f\d]{64})\b/i)?.[1]?.toLowerCase()
  if (!expected) fail(`官方 SHA-256 文件格式无法识别：${source}`)
  return { expected, source }
}

async function digest(path) {
  return createHash('sha256').update(await readFile(path)).digest('hex')
}

function run(command, args) {
  const result = spawnSync(command, args, { stdio: 'inherit', windowsHide: true })
  if (result.error) fail(`缺少系统解包工具 ${command}：${result.error.message}`)
  if (result.status !== 0) fail(`${command} 解包退出码 ${result.status}`)
}

async function findFile(root, filename) {
  for (const entry of await readdir(root, { withFileTypes: true })) {
    const path = join(root, entry.name)
    if (entry.isFile() && entry.name.toLowerCase() === filename.toLowerCase()) return path
    if (entry.isDirectory()) {
      const found = await findFile(path, filename)
      if (found) return found
    }
  }
  return null
}

async function copyNotices(root, stage, originalRoot = root) {
  if (!existsSync(root)) return
  for (const entry of await readdir(root, { withFileTypes: true })) {
    const source = join(root, entry.name)
    if (entry.isDirectory()) {
      await copyNotices(source, stage, originalRoot)
    } else if (entry.isFile() && /(license|copying|copyright|notice)/i.test(entry.name)) {
      const output = join(stage, 'licenses', relative(originalRoot, source))
      await mkdir(dirname(output), { recursive: true })
      await cp(source, output, { preserveTimestamps: true })
    }
  }
}

// DaoWave uses LibVLC for local audio. Retain the demuxers, decoders,
// resamplers and device outputs. Preserve notices separately before packaging.
const layout = 'local-audio-1'
export function includeVlcFile(relativePath) {
  const path = relativePath.replaceAll('\\', '/').toLowerCase()
  if (/^(sdk|skins|skin2|vlc\.exe|vlc-cache-gen\.exe|uninstall\.exe)(\/|$)/.test(path)) return false
  if (/^(share\/)?lua\/http(\/|$)/.test(path)) return false
  if (/^(share\/)?locale\/(?!zh([_-]|\/|$)|en([_-]|\/|$))/.test(path)) return false
  if (/^plugins\/(gui|stream_out|access_output)(\/|$)/.test(path)) return false
  if (/^plugins\/(.*\/)?lib(access_output_\w+|access_srt|rist|x264|x265|macosx|qt|skins2)_plugin\.(dylib|dll)$/.test(path)) return false
  return path !== 'plugins/plugins.dat'
}

const runtimeCopy = (root, prefix = '') => ({
  recursive: true, dereference: true, preserveTimestamps: true,
  filter: source => includeVlcFile(prefix + relative(root, source))
})

async function copyWindowsPackage(archive, stage, work) {
  run('tar', ['-xf', archive, '-C', work])
  const binary = await findFile(work, 'libvlc.dll')
  if (!binary) fail('Windows 安装包中缺少 libvlc.dll')
  const root = dirname(binary)
  const plugins = join(root, 'plugins')
  if (!existsSync(plugins)) fail('Windows 安装包中缺少 LibVLC 插件目录')
  await cp(root, stage, runtimeCopy(root))
  await copyNotices(root, stage)
}

export async function validateRuntime(root, platform, phase) {
  const windows = platform === 'windows'
  const libraries = windows ? ['libvlc.dll', 'libvlccore.dll'] : ['lib/libvlc.dylib', 'lib/libvlccore.dylib']
  for (const name of libraries) {
    const file = await stat(join(root, name)).catch(() => null)
    if (!file?.isFile() || !file.size) fail(`${phase}：${name} 缺失、为空或链接失效`)
  }
  const suffix = windows ? '_plugin.dll' : '_plugin.dylib'
  const plugins = await readdir(join(root, 'plugins'), { recursive: true, withFileTypes: true }).catch(() => [])
  if (!plugins.some(entry => entry.isFile() && entry.name.toLowerCase().endsWith(suffix))) {
    fail(`${phase}：plugins 目录中没有找到 *${suffix}`)
  }
}

export async function copyMacBundle(contents, stage) {
  const executable = join(contents, 'MacOS')
  for (const name of ['lib', 'plugins']) {
    const source = join(executable, name)
    if (!existsSync(source)) fail(`VLC.app 中缺少 Contents/MacOS/${name}`)
    await cp(source, join(stage, name), runtimeCopy(source, name + '/'))
  }
  await validateRuntime(stage, 'macos', '复制 VLC.app 后')
  for (const share of [join(executable, 'share'), join(contents, 'Resources/share')]) {
    if (existsSync(share)) await cp(share, join(stage, 'share'), runtimeCopy(share, 'share/'))
  }
  await copyNotices(contents, stage)
}

async function copyMacPackage(archive, stage, work) {
  const mount = join(work, 'mount')
  await mkdir(mount)
  let attached = false
  try {
    run('hdiutil', ['attach', '-readonly', '-nobrowse', '-mountpoint', mount, archive])
    attached = true
    const entries = await readdir(mount, { withFileTypes: true })
    const bundle = entries.find(entry => entry.isDirectory() && entry.name.toLowerCase().endsWith('.app'))
    if (!bundle) fail('macOS 安装包中没有 VLC.app')
    await copyMacBundle(join(mount, bundle.name, 'Contents'), stage)
  } finally {
    if (attached) {
      const result = spawnSync('hdiutil', ['detach', mount, '-quiet'], { stdio: 'inherit' })
      if (result.status !== 0) fail('无法卸载临时 VLC 镜像')
    }
  }
}

async function install() {
  const asset = await listing()
  const expected = await checksum(asset.url)
  try {
    const installed = JSON.parse(await readFile(join(destination, 'version.json'), 'utf8'))
    if (installed.layout === layout && installed.version === asset.version
      && installed.platform === supported.platform
      && installed.architecture === supported.architecture
      && installed.checksum === expected.expected) {
      await validateRuntime(destination, supported.platform, '检查已安装运行库时')
      console.log(`LibVLC ${asset.version} 已校验并准备完成。`)
      return
    }
  } catch {}
  const work = await mkdtemp(join(tmpdir(), 'player-vlc-'))
  const archive = join(work, asset.name)
  const stage = join(runtime, `.vlc-${randomUUID()}`)
  const backup = join(runtime, `.vlc-old-${randomUUID()}`)
  await mkdir(runtime, { recursive: true })
  try {
    console.log(`下载 VideoLAN VLC ${asset.version} (${supported.platform} ${supported.architecture})…`)
    await download(asset.url, archive)
    const actual = await digest(archive)
    if (actual !== expected.expected) fail(`SHA-256 不匹配；期望 ${expected.expected}，实际 ${actual}`)
    if (supported.platform === 'windows') await copyWindowsPackage(archive, stage, work)
    else await copyMacPackage(archive, stage, work)
    await validateRuntime(stage, supported.platform, supported.platform === 'macos' ? '卸载镜像后' : '解压 ZIP 后')
    await writeFile(join(stage, 'version.json'), `${JSON.stringify({
      layout,
      version: asset.version,
      platform: supported.platform,
      architecture: supported.architecture,
      package: asset.url,
      checksum: expected.expected,
      checksumSource: expected.source
    }, null, 2)}\n`)
    const hadPrevious = existsSync(destination)
    if (hadPrevious) await rename(destination, backup)
    try { await rename(stage, destination) }
    catch (error) {
      if (hadPrevious) await rename(backup, destination)
      throw error
    }
    if (hadPrevious) await rm(backup, { recursive: true, force: true })
    console.log(`已校验并准备 LibVLC ${asset.version}：${destination}`)
  } finally {
    await rm(work, { recursive: true, force: true })
    await rm(stage, { recursive: true, force: true })
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  if (process.argv.includes('--help')) {
    console.log('npm run media:runtime  从 VideoLAN 官方源下载当前架构 LibVLC 并验证 SHA-256')
  } else {
    try { await install() }
    catch (error) { console.error(error.message || error); process.exitCode = 1 }
  }
}
