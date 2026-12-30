import { createHash, randomUUID } from 'node:crypto'
import { spawnSync } from 'node:child_process'
import { createReadStream, createWriteStream, existsSync } from 'node:fs'
import { cp, mkdir, mkdtemp, readFile, readdir, rename, rm, stat, writeFile } from 'node:fs/promises'
import { homedir, tmpdir } from 'node:os'
import { dirname, join, relative, resolve } from 'node:path'
import { pipeline } from 'node:stream/promises'
import { setTimeout as sleep } from 'node:timers/promises'
import { pathToFileURL } from 'node:url'

// Digests from the VideoLAN release, checked independently of the download mirror.
const version = '3.0.24'
const packages = {
  'win32-x64': ['windows', 'x64', 'win64', 'win64.zip', 'fcf30850371ad10c9373cc4f0f4501e7dee49e3e9ae9f20c72fb2661a1ca6323'],
  'darwin-arm64': ['macos', 'arm64', 'macosx', 'arm64.dmg', '64a89d93cdd30b0e97131743e246373db82d6826ea882d265d46d74b136da2b7'],
  'darwin-x64': ['macos', 'intel64', 'macosx', 'intel64.dmg', '1ef6c903e2dc026d4e58ddf7b2a9ed0eb6f8caf80a9a9f46f96490340b962707']
}
// SHA-256 of the files retained by runtimeCopy in the verified official archives.
// Never package a system installation based on its reported version alone.
const runtimeDigests = {
  x64: '538bf3069babf39b8271f05f3508ed63013ac2ec1f3b4d066f1cdcf87ef03128',
  arm64: 'ed2c051bd46178e747cdb483d831eb99fa8787de24ce374bae2266252ebb4aac',
  intel64: 'dd9ed49d8ba5b249d50d1e8d1de7b03144c47e69e94a47d85aa3ed19bcc39acc'
}
const runtime = resolve('src-tauri/runtime')
const destination = join(runtime, 'vlc')

export function vlcPackage(platform = process.platform, arch = process.arch, mirror = process.env.DAOWAVE_VLC_MIRROR) {
  const target = packages[`${platform}-${arch}`]
  if (!target) fail('仅支持 Windows x64、macOS Intel 和 macOS Apple Silicon')
  const [system, architecture, directory, suffix, checksum] = target
  const roots = mirror?.trim() ? [mirror.trim()] : [
    'https://mirrors.tuna.tsinghua.edu.cn/videolan-ftp/vlc',
    'https://mirrors.aliyun.com/videolan/vlc'
  ]
  const name = `vlc-${version}-${suffix}`
  const urls = roots.map(root => {
    const url = new URL(root)
    if (url.protocol !== 'https:' || url.username || url.password || url.search || url.hash) {
      fail('DAOWAVE_VLC_MIRROR 必须是无凭据的 HTTPS 目录地址')
    }
    return `${url.href.replace(/\/+$/, '')}/${version}/${directory}/${name}`
  })
  return { platform: system, architecture, version, name, checksum, urls }
}

function fail(message) {
  throw new Error(`LibVLC 运行库准备失败：${message}`)
}

export async function request(url, consume, timeout = 120_000) {
  for (let attempt = 0; attempt < 3; attempt++) {
    try {
      const response = await fetch(url, { signal: AbortSignal.timeout(timeout) })
      if (response.ok) return await consume(response)
      await response.body?.cancel()
      const error = new Error(`镜像返回 HTTP ${response.status}`)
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

async function download(url, target) {
  await request(url, async response => {
    if (!response.body) fail(`下载源没有返回文件内容：${url}`)
    // Each attempt overwrites the incomplete file in our private temporary directory.
    await pipeline(response.body, createWriteStream(target))
  })
}

async function digest(path) {
  const hash = createHash('sha256')
  for await (const chunk of createReadStream(path)) hash.update(chunk)
  return hash.digest('hex')
}

export async function downloadPackage(asset, archive) {
  for (const url of asset.urls) {
    try {
      await download(url, archive)
    } catch (error) {
      if (url === asset.urls.at(-1)) throw error
      console.warn(`${error.message}，尝试下一个国内镜像`)
      continue
    }
    if (await digest(archive) !== asset.checksum) fail(`SHA-256 不匹配：${url}`)
    return url
  }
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
  await copyWindowsRuntime(dirname(binary), stage)
}

async function copyWindowsRuntime(root, stage) {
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

export async function runtimeDigest(root) {
  const files = await readdir(root, { recursive: true, withFileTypes: true })
  if (files.some(entry => entry.isSymbolicLink())) fail('运行库中包含未解析的链接')
  const paths = files.filter(entry => entry.isFile())
    .map(entry => relative(root, join(entry.parentPath, entry.name)).replaceAll('\\', '/')).sort()
  const hash = createHash('sha256')
  for (const name of paths) {
    if (name !== 'version.json') hash.update(name + '\0' + await digest(join(root, name)))
  }
  return hash.digest('hex')
}

function systemLocations(platform) {
  if (platform === 'macos') {
    return ['/Applications/VLC.app/Contents', join(homedir(), 'Applications/VLC.app/Contents')]
  }
  return [process.env.ProgramW6432, process.env.ProgramFiles].filter(Boolean)
    .map(directory => join(directory, 'VideoLAN', 'VLC'))
}

export async function reuseSystemVlc(asset, stage, locations = systemLocations(asset.platform)) {
  for (const path of new Set(locations)) {
    if (!existsSync(path)) continue
    try {
      if (asset.platform === 'macos') await copyMacBundle(path, stage)
      else await copyWindowsRuntime(path, stage)
      if (await runtimeDigest(stage) === runtimeDigests[asset.architecture]) {
        console.log('复用本机 VLC，运行库和插件与官方发行包一致。')
        return true
      }
    } catch {
      // A partial or inaccessible installation must not replace a working runtime.
    }
    await rm(stage, { recursive: true, force: true })
  }
  return false
}

async function prepareRuntime(asset, stage, work) {
  if (await reuseSystemVlc(asset, stage)) return 'system'
  const archive = join(work, asset.name)
  const cache = join('.runtime-cache', 'vlc', asset.name)
  let source
  for (const path of [process.env.DAOWAVE_VLC_ARCHIVE, cache]) {
    if (!path || !existsSync(path)) continue
    await cp(path, archive)
    if (await digest(archive) === asset.checksum) {
      console.log('复用已校验的本机安装包', asset.name)
      source = 'local-archive'
      break
    }
    console.warn('跳过校验不匹配的本机安装包', asset.name)
  }
  if (!source) {
    console.log(`下载 VideoLAN VLC ${asset.version} (${asset.platform} ${asset.architecture})…`)
    source = await downloadPackage(asset, archive)
    await mkdir(dirname(cache), { recursive: true })
    await cp(archive, cache)
  }
  if (asset.platform === 'windows') await copyWindowsPackage(archive, stage, work)
  else await copyMacPackage(archive, stage, work)
  return source
}

async function install() {
  const asset = vlcPackage()
  try {
    const installed = JSON.parse(await readFile(join(destination, 'version.json'), 'utf8'))
    if (installed.layout === layout && installed.version === asset.version
      && installed.platform === asset.platform
      && installed.architecture === asset.architecture
      && installed.checksum === asset.checksum) {
      await validateRuntime(destination, asset.platform, '检查已安装运行库时')
      if (await runtimeDigest(destination) !== (installed.runtimeDigest || runtimeDigests[asset.architecture])) {
        fail('本机 LibVLC 文件发生变化')
      }
      console.log(`复用已校验的 LibVLC ${asset.version}。`)
      return
    }
  } catch {}
  const work = await mkdtemp(join(tmpdir(), 'player-vlc-'))
  const stage = join(runtime, `.vlc-${randomUUID()}`)
  const backup = join(runtime, `.vlc-old-${randomUUID()}`)
  await mkdir(runtime, { recursive: true })
  try {
    const url = await prepareRuntime(asset, stage, work)
    await validateRuntime(stage, asset.platform, asset.platform === 'macos' ? '卸载镜像后' : '解压 ZIP 后')
    await writeFile(join(stage, 'version.json'), `${JSON.stringify({
      layout,
      version: asset.version,
      platform: asset.platform,
      architecture: asset.architecture,
      package: url,
      runtimeDigest: await runtimeDigest(stage),
      checksum: asset.checksum,
      checksumSource: `VideoLAN ${version}/${asset.name}.sha256`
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
    console.log('npm run media:runtime  优先复用本机 LibVLC，缺失时从国内镜像下载并校验')
  } else {
    try { await install() }
    catch (error) { console.error(error.message || error); process.exitCode = 1 }
  }
}
