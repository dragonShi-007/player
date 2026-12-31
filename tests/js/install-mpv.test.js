import { test } from 'node:test'
import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { mkdtemp, readFile, rm } from 'node:fs/promises'
import { join } from 'node:path'
import { tmpdir } from 'node:os'
import { mpvPackage, downloadPackage, prepareMacLibrary } from '../../scripts/install-mpv.mjs'

test('Mac 动态库路径在 -verify_arch 前，架构校验成功后才签名', () => {
  const lib = '/Users/test/Dao Wave/runtime/libass.dylib'
  for (const [arch,expected] of [['arm64','arm64'],['x64','x86_64']]) {
    const calls = []
    prepareMacLibrary(lib,arch,(cmd,args) => calls.push([cmd,...args]))
    assert.deepEqual(calls,[
      ['lipo',lib,'-verify_arch',expected],
      ['codesign','--force','--sign','-',lib]
    ])
  }
  const calls = []
  assert.throws(() => prepareMacLibrary(lib,'arm64',cmd => {
    calls.push(cmd)
    throw Error('wrong architecture')
  }),/wrong architecture/)
  assert.deepEqual(calls,['lipo'])
})

test('两种 Mac 架构各自锁定 libmpv，镜像不能替换校验值', () => {
  const digests = new Set()
  for (const [platform,arch,file] of [['darwin','x64','macos-amd64'],['darwin','arm64','macos-arm64']]) {
    const asset = mpvPackage(platform,arch,'')
    const mirror = mpvPackage(platform,arch,'https://example.org/mpv/')
    assert.ok(asset.filename.includes(file))
    assert.equal(mirror.urls[0],'https://example.org/mpv/' + asset.filename)
    assert.equal(asset.checksum,mirror.checksum)
    assert.match(asset.checksum,/^[a-f0-9]{64}$/)
    digests.add(asset.checksum)
  }
  assert.equal(digests.size,2)
  assert.throws(()=>mpvPackage('win32','x64'),/仅支持/)
  assert.throws(()=>mpvPackage('win32','arm64'),/仅支持/)
  assert.throws(()=>mpvPackage('darwin','arm64','http://example.org'),/HTTPS/)
})

test('镜像返回错误内容时重新获取，所有来源校验失败时拒绝解包', async t => {
  const dir = await mkdtemp(join(tmpdir(),'dao-mpv-'))
  t.after(()=>rm(dir,{recursive:true,force:true}))
  const file = join(dir,'archive')
  const checksum = createHash('sha256').update('original').digest('hex')
  t.mock.method(globalThis,'fetch',async url=>new Response(url))
  assert.equal(await downloadPackage({urls:['html','original'],checksum},file),'original')
  assert.equal(await readFile(file,'utf8'),'original')
  await assert.rejects(downloadPackage({urls:['html'],checksum},file),/SHA-256/)
})
