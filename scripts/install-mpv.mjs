import { createHash } from 'node:crypto'
import { execFileSync } from 'node:child_process'
import { createReadStream, createWriteStream, existsSync } from 'node:fs'
import { mkdir, mkdtemp, readdir, rename, rm, readFile, writeFile } from 'node:fs/promises'
import { join, resolve } from 'node:path'
import { pipeline } from 'node:stream/promises'
import { setTimeout as sleep } from 'node:timers/promises'
import { pathToFileURL } from 'node:url'
import { mpvRuntime } from './mpv-runtime.mjs'

// Pin the asset and digest together. Never trust a checksum supplied by a mirror.
export function mpvPackage(platform, arch, mirror = process.env.DAOWAVE_MPV_MIRROR) {
  const windows = platform === 'win32'
  const target = platform + '-' + arch
  const checksum = {
    'win32-x64':'9f7cb0c52e4e1297aa5ab2e33fe59273b81646a8d93b9361042d8d4c875d3af5',
    'darwin-arm64':'c59b130357c8dadf537ea5ba290a10552735392d51991245a71c10fc7775937b',
    'darwin-x64':'0470f6b6b8643cf5612833016d25385d88f394c03380614b78054a8d1775dce3'
  }[target]
  if (!checksum) throw Error('仅支持 Windows x64 和 macOS arm64/x64')
  const filename = windows ? 'mpv-dev-x86_64-20261210-git-afd386480c.7z'
    : 'libmpv-libs_v0.7.5_macos-' + (arch === 'arm64' ? arch : 'amd64') + '-video-default.tar.gz'
  const path = (windows ? 'shinchiro/mpv-winbuild-cmake/releases/download/20261210/'
    : 'media-kit/libmpv-darwin-build/releases/download/v0.7.5/') + filename
  const urls = ['https://mirrors.sjtug.sjtu.edu.cn/github-release/' + path,'https://github.com/' + path]
  if (mirror) {
    if (new URL(mirror).protocol !== 'https:') throw Error('libmpv 镜像必须使用 HTTPS')
    urls.unshift(mirror.replace(/\/+$/, '') + '/' + filename)
  }
  return { filename, target, windows, checksum, urls }
}

async function digest(file) {
  const hash = createHash('sha256')
  for await (const chunk of createReadStream(file)) hash.update(chunk)
  return hash.digest('hex')
}

export async function downloadPackage(asset, file) {
  for (const url of asset.urls) {
    for (let attempt = 0; attempt < 3; attempt++) {
      try {
        const response = await fetch(url, { signal:AbortSignal.timeout(90000) })
        if (!response.ok || !response.body) {
          await response.body?.cancel()
          throw Error('HTTP ' + response.status)
        }
        await pipeline(response.body, createWriteStream(file))
        if (await digest(file) === asset.checksum) return url
        console.warn('丢弃校验失败的下载', url)
        break
      } catch (error) {
        console.warn(url, error.message)
        if (/^HTTP 40/.test(error.message) || attempt >= 2) break
        await sleep(1000 * (attempt + 1))
      }
    }
  }
  throw Error('无法获取通过 SHA-256 校验的 ' + asset.filename)
}

async function manifest(dir, asset) {
  const files = (await readdir(dir)).filter(name => name !== 'manifest.json').sort()
  const hashes = {}
  for (const name of files) hashes[name] = await digest(join(dir,name))
  return JSON.stringify({ archive:asset.checksum, files:hashes })
}

export function prepareMacLibrary(lib, arch, run = execFileSync) {
  // Apple lipo treats every argument after -verify_arch as an architecture.
  run('lipo',[lib,'-verify_arch',arch === 'x64' ? 'x86_64' : arch])
  run('codesign',['--force','--sign','-',lib])
}

export async function prepareMpv(platform = process.platform, arch = process.arch) {
  const asset = mpvPackage(platform, arch)
  if (process.env.DAOWAVE_MPV_BUNDLE) return mpvRuntime(process.env.DAOWAVE_MPV_BUNDLE,asset.windows)
  const root = resolve('.runtime-cache/mpv')
  const dir = join(root,asset.target)
  const archive = join(root,asset.filename)
  const marker = join(dir,'manifest.json')
  if (existsSync(marker) && await readFile(marker,'utf8') === await manifest(dir,asset)) {
    console.log('复用已校验的 libmpv', dir)
    return mpvRuntime(dir,asset.windows)
  }
  await mkdir(root,{recursive:true})
  const work = await mkdtemp(join(root,'prepare-'))
  try {
    if (!existsSync(archive) || await digest(archive) !== asset.checksum) {
      const tmp = join(work,asset.filename)
      await downloadPackage(asset,tmp)
      await rename(tmp,archive)
    }
    const out = join(work,'runtime')
    await mkdir(out)
    if (asset.windows) {
      // Windows ships bsdtar (libarchive) with 7z read support.
      execFileSync('tar',['-xf',archive,'-C',out,'libmpv-2.dll'])
    } else {
      execFileSync('tar',['-xzf',archive,'-C',out,'--strip-components','1'])
      await rename(join(out,'libmpv.dylib'),join(out,'libmpv.2.dylib'))
      for (const name of await readdir(out)) {
        if (!name.endsWith('.dylib')) continue
        prepareMacLibrary(join(out,name),arch)
      }
    }
    mpvRuntime(out,asset.windows)
    await writeFile(join(out,'manifest.json'),await manifest(out,asset))
    await rm(dir,{recursive:true,force:true})
    await rename(out,dir)
    return mpvRuntime(dir,asset.windows)
  } finally { await rm(work,{recursive:true,force:true}) }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) await prepareMpv()
