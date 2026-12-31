import { readdirSync, statSync } from 'node:fs'
import { join, resolve } from 'node:path'

// Explicit opt-in only. The directory must contain the target architecture's
// relocatable libraries, with any dependencies in the same directory.
export function mpvRuntime(folder, windows) {
  if (!folder) return null
  const root = resolve(folder)
  const primary = windows ? 'libmpv-2.dll' : 'libmpv.2.dylib'
  const entries = readdirSync(root,{withFileTypes:true}).filter(e=>e.isFile())
  if (!entries.some(e => e.name === primary)) throw Error('缺少原生解码库 ' + join(root,primary))
  const files = {}
  for (const entry of entries) {
    const name = entry.name
    const library = windows ? /\.dll$/i.test(name) : /\.dylib$/.test(name)
    if (!library && !/^(license|copying|notice|copyright)([.-].*)?$/i.test(name)) continue
    const src = join(root,name)
    if (statSync(src).size === 0) throw Error('无效的运行库文件 ' + src)
    if (windows) files[src] = 'mpv/' + name
    else files[(library ? 'Frameworks/' : 'Resources/mpv/') + name] = src
  }
  return files
}
