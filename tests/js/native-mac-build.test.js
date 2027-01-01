import { test } from 'node:test'
import assert from 'node:assert/strict'
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { tmpdir } from 'node:os'
import { buildNative } from '../../scripts/build-native-mac.mjs'

test('原生包自检通过才替换应用，快速版不生成 DMG，精简版不内置引擎', { skip:process.platform === 'win32' }, t => {
  const dir = mkdtempSync(join(tmpdir(),'Dao Wave '))
  const cwd = process.cwd()
  const env = { ...process.env }
  t.after(() => {
    process.chdir(cwd)
    for (const key of Object.keys(process.env)) if (!(key in env)) delete process.env[key]
    Object.assign(process.env, env)
    rmSync(dir,{recursive:true,force:true})
  })
  process.chdir(dir)
  process.env.CARGO_TARGET_DIR = join(dir,'target')
  process.env.MACOSX_DEPLOYMENT_TARGET = '12.0'
  process.env.PATH = dir + ':' + env.PATH
  const arch = process.arch === 'arm64' ? 'aarch64' : 'x86_64'
  function put(path, data='fixture') {
    mkdirSync(dirname(path), { recursive:true })
    writeFileSync(path, data, { mode:0o755 })
  }
  put('src-tauri/tauri.conf.json',JSON.stringify({version:'1.0.2',identifier:'example.native'}))
  put('src-tauri/icons/icon.icns')
  put('licenses/mpv/GPL-2.txt')
  put('licenses/YAMNet.txt',readFileSync(join(cwd,'licenses/YAMNet.txt')))
  put('LICENSE-THIRD-PARTY.md')
  put('macos/DaoWave/Window.swift')
  for (const kind of ['audio','video']) {
    const file = 'src/learning/' + kind + '-extensions.json'
    put(file, readFileSync(join(cwd,file)))
  }
  if (process.platform !== 'darwin') put('plutil','#!/bin/sh\ntest "$1" = "-lint" && test -s "$2"\n')
  put('libmpv.2.dylib')
  put('target/release/libdao_core.dylib')
  for (const name of ['ffmpeg','learning-engine']) put('src-tauri/binaries/'+name+'-'+arch+'-apple-darwin','#!/bin/sh\nexit 0\n')
  for (const name of ['cargo','codesign','install_name_tool','otool']) put(name,'#!/bin/sh\nexit 0\n')
  put('xcrun', '#!/bin/sh\nfor last do :; done\nprintf \'#!/bin/sh\\nexit "$CHECK_STATUS"\\n\' >"$last"\nchmod +x "$last"\n')
  put('hdiutil', '#!/bin/sh\nfor last do :; done\nif [ "$1" = create ]; then echo image >"$last"; else test -s "$last"; fi\n')
  const options = {fast:true,lite:false,stage:()=>{},mpv:{'Frameworks/libmpv.2.dylib':'libmpv.2.dylib'}}
  const bundle = 'target/release/bundle/'
  const app = bundle+'macos/DaoWave.app/Contents/'
  const executable = app+'MacOS/DaoWave'
  put(executable,'previous')
  process.env.CHECK_STATUS = '1'
  assert.throws(()=>buildNative(options),/check-bundled-audio/)
  assert.equal(readFileSync(executable,'utf8'),'previous')
  process.env.CHECK_STATUS = '0'
  buildNative(options)
  assert.match(readFileSync(app+'Resources/licenses/YAMNet.txt','utf8'),/Apache License/)
  assert.equal(existsSync(bundle+'dmg'),false)
  const plist = readFileSync(app+'Info.plist','utf8')
  for (const permission of ['NSCameraUsageDescription', 'NSMicrophoneUsageDescription']) {
    assert.match(plist, new RegExp(`<key>${permission}</key><string>[^<]+</string>`))
  }
  assert.match(plist, /<key>CFBundleDocumentTypes<\/key>/)
  for (const ext of ['mkv','mp4','flac','m4a']) assert.ok(plist.includes('<string>'+ext+'</string>'))
  for (const file of ['MacOS/learning-engine','MacOS/ffmpeg','Frameworks/libdao_core.dylib','Frameworks/libmpv.2.dylib','Resources/licenses/mpv/GPL-2.txt']) {
    assert.ok(existsSync(app+file),file)
  }
  buildNative({...options,fast:false,lite:true})
  assert.ok(existsSync(bundle+'dmg/DaoWave_1.0.2_'+arch+'.dmg'))
  assert.equal(existsSync(app+'MacOS/learning-engine'),false)
})
