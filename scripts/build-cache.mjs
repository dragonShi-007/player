import { lstat, readdir, rm } from 'node:fs/promises'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { bytes } from '../src/learning/media-format.js'

const root = dirname(dirname(fileURLToPath(import.meta.url)))
const groups = {
  work: ['.runtime-cache/work', 'node_modules/.vite', 'src-tauri/target/debug/incremental', 'src-tauri/target/fast/release/incremental'],
  downloads: ['.runtime-cache/vlc', '.runtime-cache/model-support'],
  python: ['arm64', 'arm64-mlx', 'x64'].map(name => '.runtime-cache/python-' + name),
  rust: ['src-tauri/target/debug', 'src-tauri/target/fast']
}

// Do not traverse links (including Windows junctions) even when an ancestor
// of an allowlisted directory was replaced after the build.
async function check(base, relative) {
  let path = base
  for (const part of relative.split('/')) {
    path = join(path, part)
    let entry
    try { entry = await lstat(path) }
    catch (error) { if (error.code === 'ENOENT') return false; throw error }
    if (!entry.isDirectory() || entry.isSymbolicLink()) throw Error('跳过非目录或链接 ' + path)
  }
  return true
}

async function size(path) {
  let total = 0
  for (const entry of await readdir(path, {withFileTypes:true})) {
    if (['.vault-id','video.json','Player Videos','DaoWave Private'].includes(entry.name)) {
      throw Error('发现媒体库，已停止清理 ' + path)
    }
    const file = join(path, entry.name)
    if (entry.isDirectory() && !entry.isSymbolicLink()) total += await size(file)
    else if (entry.isFile()) total += (await lstat(file)).size
  }
  return total
}

export async function scan(base, group, remove = false) {
  if (group !== 'all' && !Object.hasOwn(groups, group)) throw Error('可选分组为 work、downloads、python、rust、all')
  const paths = group === 'all' ? Object.values(groups).flat() : groups[group]
  const results = []
  for (const relative of paths) {
    if (paths.some(parent => relative.startsWith(parent + '/'))) continue
    if (!await check(base, relative)) continue
    const path = join(base,relative)
    results.push({relative, size:await size(path)})
  }
  if (remove) for (const {relative} of results) {
    if (await check(base,relative)) await rm(join(base,relative), {recursive:true})
  }
  return results
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const [action,...args] = process.argv.slice(2)
  const clean = action === 'clean'
  const remove = clean && args.includes('--yes')
  const names = args.filter(arg => arg !== '--yes')
  if (!['status','clean'].includes(action) || names.length > 1) throw Error('使用 status 或 clean [分组] [--yes]')
  const rows = await scan(root, names[0] ?? (clean ? 'work' : 'all'), remove)
  for (const row of rows) console.log(bytes(row.size).padStart(12), row.relative)
  console.log(remove ? '已清理' : '预计占用', bytes(rows.reduce((n,row) => n+row.size,0)))
  if (clean && !remove) console.log('仅预览。关闭构建进程后追加 --yes 才会删除。')
}
