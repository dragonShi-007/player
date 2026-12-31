import test from 'node:test'
import assert from 'node:assert/strict'
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { NativeVideo, frameSize, verifyNative } from '../../src/learning/native-video.js'
import { playbackPreferences } from '../../src/learning/playback-options.js'
import { mpvRuntime } from '../../scripts/mpv-runtime.mjs'

test('原生解码默认 libmpv，兼容旧设置，目标画面不拉伸、不超过原始分辨率或 4K 传输预算', () => {
  assert.equal(playbackPreferences({}).videoEngine,'mpv')
  assert.equal(playbackPreferences({videoEngine:'unexpected'}).videoEngine,'mpv')
  for (const mode of ['system','mpv']) assert.equal(playbackPreferences({videoEngine:mode}).videoEngine,mode)
  assert.deepEqual(frameSize(1280,720,1600,900,2),{width:1280,height:720})
  assert.deepEqual(frameSize(3840,2160,800,500,2),{width:1600,height:900})
  const { width,height } = frameSize(8192,8192,8192,8192,2)
  assert.ok(width * height <= 8847360)
  assert.equal(width,height)
})

test('批量验证要求完整首帧并释放会话，失败不会留住解码器', async () => {
  for (const ok of [true,false]) {
    const commands = []
    const result = verifyNative('mkv:local',1,async (cmd,args) => {
      commands.push(cmd)
      assert.equal(args.sourceUrl,'mkv:local')
      if (cmd === 'mpv_open') return {id:'decoder',duration:1,track:1}
      assert.equal(args.id,'decoder')
      if (cmd === 'mpv_frame') return new ArrayBuffer(ok ? 160*90*4 : 0)
    })
    if (ok) assert.equal((await result).track,1)
    else await assert.rejects(result,/完整画面/)
    assert.deepEqual(commands,['mpv_open','mpv_frame','mpv_close'])
  }
})

test('原生控制按顺序生效，暂停时跳转完成后更新字幕时钟，片尾只触发一次', async () => {
  const controls = [], events = []
  let time = 0, eof = false, releases = 0
  const decoder = new NativeVideo('mkv:public',{}, {id:'native',duration:6},assert.fail,async (cmd,args) => {
    if (cmd === 'mpv_close') { releases++; return }
    assert.equal(cmd,'mpv_control')
    const { type,value } = args.action
    controls.push([type,value])
    if (type === 'seek') time = value
    return {time,ended:eof,dropped:3}
  })
  for (const e of ['seeking','seeked','play','pause','ended']) decoder.addEventListener(e,()=>events.push(e))
  decoder.currentTime = 4
  await decoder.control('status')
  assert.equal(decoder.currentTime,4)
  decoder.volume = .5
  decoder.muted = true
  decoder.playbackRate = 1.5
  await decoder.play()
  decoder.pause()
  await decoder.play()
  time = 6
  eof = true
  await decoder.control('status')
  await decoder.control('status')
  assert.deepEqual(events,['seeking','seeked','play','pause','play','ended'])
  assert.deepEqual(controls.slice(2,5),[['volume',.5],['volume',0],['speed',1.5]])
  assert.equal(decoder.getVideoPlaybackQuality().droppedVideoFrames,3)
  decoder.close()
  decoder.close()
  assert.equal(releases,1)
})

test('独立打包只选择平台库和许可文件，缺少主库时及早报错', t => {
  const dir=mkdtempSync(join(tmpdir(),'daowave-mpv-'))
  t.after(()=>rmSync(dir,{recursive:true,force:true}))
  assert.throws(()=>mpvRuntime(undefined,false),/libmpv/)
  assert.throws(()=>mpvRuntime(dir,true),/libmpv-2/)
  for (const name of ['libmpv-2.dll','libmpv.2.dylib','LICENSE.txt','user.mkv']) writeFileSync(join(dir,name),'x')
  const win=Object.values(mpvRuntime(dir,true))
  const mac=Object.keys(mpvRuntime(dir,false))
  assert.deepEqual(win.sort(),['mpv/LICENSE.txt','mpv/libmpv-2.dll'])
  assert.deepEqual(mac.sort(),['Frameworks/libmpv.2.dylib','Resources/mpv/LICENSE.txt'])
})

test('异常文件持续定位时停止解码并关闭会话', async () => {
  let error, releases = 0
  const decoder = new NativeVideo('mkv:public',{}, {id:'test',duration:100},e=>{error=e},async cmd => {
    if (cmd === 'mpv_close') { releases++; return }
    return {time:20,seeking:true,ended:false,dropped:0}
  })
  decoder.currentTime = 20
  await decoder.pending
  decoder.seekStarted = performance.now() - 16000
  await decoder.control('status')
  assert.match(error.message,/定位超时/)
  assert.equal(releases,1)
  assert.equal(decoder.closed,true)
})
