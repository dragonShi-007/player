import { test } from 'node:test'
import assert from 'node:assert/strict'
import { mkdtemp, mkdir, writeFile, readFile, symlink, rm } from 'node:fs/promises'
import { join } from 'node:path'
import { tmpdir } from 'node:os'
import { scan } from '../../scripts/build-cache.mjs'

test('缓存预览不修改文件，清理跳过发布版本且拒绝跳转到外部目录', async t => {
  const base = await mkdtemp(join(tmpdir(),'dao-test-'))
  t.after(() => rm(base,{recursive:true,force:true}))
  const work = join(base,'.runtime-cache/work')
  const release = join(base,'src-tauri/target/release')
  for (const dir of [work,release]) {
    await mkdir(dir,{recursive:true})
    await writeFile(join(dir,'test'),'test')
  }
  assert.equal((await scan(base,'all'))[0].size,4)
  assert.equal((await scan(base,'work',true)).length,1)
  assert.equal((await scan(base,'all')).length,0)
  await symlink(release,work,'junction')
  await assert.rejects(scan(base,'all',true),/链接/)
  await assert.rejects(scan(base,'..',true))
  assert.equal(await readFile(join(release,'test'),'utf8'),'test')
})
