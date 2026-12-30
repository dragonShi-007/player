import { execFileSync } from 'node:child_process'
import { existsSync, readFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'
import { isDeepStrictEqual } from 'node:util'

// Accept an existing npm install, including one made before the first build.
// npm's hidden lock records the integrity and platform-specific packages it installed.
export function nodeDependenciesReady(root = '.') {
  const json = path => JSON.parse(readFileSync(join(root, path), 'utf8'))
  try {
    const manifest = json('package.json')
    const locked = json('package-lock.json').packages
    const installed = json('node_modules/.package-lock.json').packages
    for (const field of ['dependencies', 'devDependencies', 'optionalDependencies']) {
      if (!isDeepStrictEqual(manifest[field], locked[''][field])) return false
    }
    for (const [path, expected] of Object.entries(locked)) {
      if (!path || (expected.os && !expected.os.includes(process.platform))
        || (expected.cpu && !expected.cpu.includes(process.arch))) continue
      const actual = installed[path]
      if (actual?.version !== expected.version || actual.integrity !== expected.integrity) return false
      const pkg = json(join(path, 'package.json'))
      if (pkg.version !== expected.version || (pkg.main && !existsSync(join(root, path, pkg.main)))) return false
    }
    return ['vite', 'tauri'].every(tool =>
      existsSync(join(root, 'node_modules/.bin', tool + (process.platform === 'win32' ? '.cmd' : ''))))
  } catch {
    return false
  }
}

export function ensureNodeDependencies() {
  if (nodeDependenciesReady()) {
    console.log('复用本机 npm 依赖，版本与锁文件匹配。')
    return
  }
  console.log('npm 依赖缺失或不匹配，优先从本机缓存安装…')
  const args = ['ci', '--include=dev', '--include=optional', '--prefer-offline', '--fetch-retries=4', '--no-audit', '--no-fund']
  if (process.env.npm_execpath) {
    execFileSync(process.execPath, [process.env.npm_execpath, ...args], { stdio: 'inherit' })
  } else {
    execFileSync('npm', args, { stdio: 'inherit', shell: process.platform === 'win32' })
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) ensureNodeDependencies()
