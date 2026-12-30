import test from 'node:test'
import assert from 'node:assert/strict'
import { lstat, mkdir, mkdtemp, readFile, rename, rm, symlink, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { request, copyMacBundle, includeVlcFile, validateRuntime } from '../../scripts/install-vlc.mjs'

async function temporaryDirectory(context) {
  const root = await mkdtemp(join(tmpdir(), 'player-vlc-test-'))
  context.after(() => rm(root, { recursive: true, force: true }))
  return root
}

test('macOS 卸载 DMG 并移动运行库后，主库、核心库和插件仍能独立读取', { skip: process.platform === 'win32' }, async context => {
  const root = await temporaryDirectory(context)
  const mount = join(root, '挂载 目录')
  const contents = join(mount, 'VLC.app/Contents')
  const lib = join(contents, 'MacOS/lib')
  const plugins = join(contents, 'MacOS/plugins')
  await mkdir(lib, { recursive: true })
  await mkdir(plugins)
  await mkdir(join(contents, 'MacOS/share'))
  await writeFile(join(contents, 'MacOS/share/data'), 'shared')
  for (const name of ['libvlc', 'libvlccore']) {
    await writeFile(join(lib, `${name}.5.dylib`), name)
    await symlink(`${name}.5.dylib`, join(lib, `${name}.dylib`))
  }
  await writeFile(join(contents, 'codec.dylib'), 'codec')
  await symlink(join(contents, 'codec.dylib'), join(plugins, 'libtest_plugin.dylib'))
  const stage = join(root, 'stage')
  const installed = join(root, 'vlc')
  await copyMacBundle(contents, stage)
  await rm(mount, { recursive: true })
  await rename(stage, installed)
  await validateRuntime(installed, 'macos', '卸载镜像后')
  for (const name of ['libvlc', 'libvlccore']) {
    const library = join(installed, 'lib', `${name}.dylib`)
    assert.ok((await lstat(library)).isFile())
    assert.equal(await readFile(library, 'utf8'), name)
  }
  assert.equal(await readFile(join(installed, 'plugins/libtest_plugin.dylib'), 'utf8'), 'codec')
  assert.equal(await readFile(join(installed, 'share/data'), 'utf8'), 'shared')
})

test('Windows 检查区分缺少核心库和只有缓存的插件目录，支持分层插件', async context => {
  const root = await temporaryDirectory(context)
  await writeFile(join(root, 'libvlc.dll'), 'vlc')
  await assert.rejects(validateRuntime(root, 'windows', '解压后'), /解压后：libvlccore\.dll/)
  await writeFile(join(root, 'libvlccore.dll'), 'core')
  await mkdir(join(root, 'plugins/codec'), { recursive: true })
  await writeFile(join(root, 'plugins/plugins.dat'), 'cache')
  await assert.rejects(validateRuntime(root, 'windows', '解压后'), /解压后：plugins/)
  await writeFile(join(root, 'plugins/codec/libtest_plugin.dll'), 'codec')
  await validateRuntime(root, 'windows', '解压后')
})

test('精简本地音频包保留音轨、解码器、输出设备与模型所需库', () => {
  for (const file of ['plugins/audio_output/libmmdevice_plugin.dll', 'plugins/libauhal_plugin.dylib',
    'plugins/libavcodec_plugin.dylib', 'plugins/demux/libmp4_plugin.dll', 'plugins/libflac_plugin.dylib',
    'lib/libvlccore.dylib', 'libvlc.dll', 'share/locale/zh_CN/LC_MESSAGES/vlc.mo', 'COPYING']) {
    assert.equal(includeVlcFile(file), true, file)
  }
  for (const file of ['VLC.exe', 'plugins/gui/libqt_plugin.dll', 'plugins/libaccess_output_srt_plugin.dylib',
    'share/locale/fr/LC_MESSAGES/vlc.mo', 'plugins/plugins.dat', 'sdk/lib', 'share/lua/http/index.html']) {
    assert.equal(includeVlcFile(file), false, file)
  }
})

test('LibVLC 下载会重试临时故障，永久错误立即返回', async context => {
  const statuses = [503, 200, 404]
  const fetch = context.mock.method(globalThis, 'fetch', async () => new Response('ok', {status:statuses.shift()}))
  const read = response => response.text()
  const url = 'https://example.test/vlc.dmg'
  assert.equal(await request(url, read), 'ok')
  await assert.rejects(request(url, read), /HTTP 404/)
  assert.equal(fetch.mock.callCount(), 3)
})
