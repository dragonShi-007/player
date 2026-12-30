import test from 'node:test'
import assert from 'node:assert/strict'
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { nodeDependenciesReady } from '../../scripts/ensure-node.mjs'

test('只复用与锁文件和本机架构匹配且入口完整的 npm 依赖', async context => {
  const root = await mkdtemp(join(tmpdir(), 'dao-deps-'))
  context.after(() => rm(root, { recursive: true, force: true }))
  const save = (name, value) => writeFile(join(root, name), JSON.stringify(value))
  const pkg = { version: '1.2.3', integrity: 'digest' }
  const manifest = { dependencies: { example: '^1.2.0' } }
  const installed = { 'node_modules/example': pkg }
  const packages = { '': manifest, ...installed, 'node_modules/foreign': { cpu: ['other'] } }
  await save('package.json', manifest)
  await save('package-lock.json', { packages })
  assert.equal(nodeDependenciesReady(root), false)
  await mkdir(join(root, 'node_modules/example'), { recursive: true })
  await mkdir(join(root, 'node_modules/.bin'))
  for (const tool of ['vite', 'tauri']) {
    await save('node_modules/.bin/' + tool + (process.platform === 'win32' ? '.cmd' : ''), '')
  }
  await save('node_modules/.package-lock.json', { packages: installed })
  await save('node_modules/example/package.json', { version: pkg.version, main: './index.js' })
  assert.equal(nodeDependenciesReady(root), false)
  await save('node_modules/example/index.js', '')
  assert.equal(nodeDependenciesReady(root), true)
  await save('node_modules/example/package.json', { version: '1.2.4' })
  assert.equal(nodeDependenciesReady(root), false)
  await save('node_modules/example/package.json', pkg)
  await save('package.json', { dependencies: { example: '^2' } })
  assert.equal(nodeDependenciesReady(root), false)
  await save('package.json', manifest)
  await save('node_modules/.package-lock.json', { packages: { 'node_modules/example': { ...pkg, integrity: 'changed' } } })
  assert.equal(nodeDependenciesReady(root), false)
})
