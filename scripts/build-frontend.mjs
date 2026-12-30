// Keep unchanged dist files and timestamps intact. Rewriting embedded assets
// on every build can force Cargo to relink the application.
import { createHash } from 'node:crypto'
import { existsSync, lstatSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'

function fingerprint(paths, settings = {}) {
  const hash = createHash('sha256').update(JSON.stringify(settings))
  function add(path) {
    const stat = lstatSync(path)
    if (stat.isDirectory()) {
      for (const name of readdirSync(path).sort()) add(join(path, name))
    } else if (stat.isFile()) {
      hash.update(JSON.stringify([path, stat.size])).update(readFileSync(path))
    } else {
      throw new Error('不能缓存链接文件')
    }
  }
  try {
    for (const path of paths) add(path)
    return hash.digest('hex')
  } catch {
    return null
  }
}

export async function prepareFrontend(root, build) {
  const cache = join(root, '.runtime-cache', 'desktop-frontend.json')
  const dist = join(root, 'dist')
  const settings = Object.keys(process.env).filter(k => k.startsWith('VITE_') || k === 'NODE_ENV').sort()
    .map(k => [k, process.env[k]])
  const paths = ['src', 'index.html', 'vite.config.js', 'package.json', 'package-lock.json',
    'scripts/build-frontend.mjs', 'node_modules/.package-lock.json', 'public',
    '.env', '.env.local', '.env.production', '.env.production.local']
    .map(name => join(root, name)).filter(path => existsSync(path))
  const inputs = fingerprint(paths, [process.version, process.arch, settings])
  let saved
  try { saved = JSON.parse(readFileSync(cache, 'utf8')) } catch { /* first build */ }
  if (inputs && saved?.inputs === inputs && saved.outputs && existsSync(join(dist, 'index.html'))
    && fingerprint([dist]) === saved.outputs) {
    console.log('前端源码与构建产物一致，复用 dist。')
    return
  }
  await build()
  mkdirSync(join(root, '.runtime-cache'), { recursive: true })
  writeFileSync(cache, JSON.stringify({ inputs, outputs: fingerprint([dist]) }))
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  const start = performance.now()
  await prepareFrontend(process.cwd(), async () => (await import('vite')).build())
  console.log(`[耗时] 前端 ${((performance.now() - start) / 1000).toFixed(1)} 秒`)
}
