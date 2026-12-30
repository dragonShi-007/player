import test from 'node:test'
import assert from 'node:assert/strict'
import { convertVideo } from '../../src/learning/video-conversion.js'
import { useLibraryVideo } from '../../src/useLibraryVideo.js'
import { createRenderer, h, ref } from 'vue'

const entry = { id:'large', path:'/test/movie.mkv', bytes:26 * 1024 ** 3, requiresRemux:true }
const session = () => ({entry, source:entry.path, url:'pending:movie'})

function mockPlayer(context, playable) {
  const calls = []
  globalThis.window = { isTauri:true, __TAURI_INTERNALS__: {
    transformCallback:()=>1, convertFileSrc:()=> 'preview://localhost/result.mp4',
    invoke:async (name,args)=>{
      calls.push(name)
      if (name === 'prepare_playback') {
        assert.equal(args.force,false)
        args.onProgress.onmessage({stage:'opening',openingUrl:'http://127.0.0.1/short.mp4',progress:5})
        return 'http://127.0.0.1/result.mp4'
      }
      if (name === 'embedded_subtitles') return {tracks:[]}
      if (name === 'commit_video') return {path:'/test/result.mp4'}
    }
  }}
  globalThis.document = { body:{append(){}}, createElement:()=>({
    set src(url) {
      assert.ok(!url.includes('pending:'))
      calls.push('probe')
      if (playable) this.onloadeddata()
      else this.onerror()
    },
    readyState:2, videoWidth:1920, duration:3600, style:{},
    setAttribute(){}, removeAttribute(){}, load(){}, remove(){}
  })}
  context.after(()=>{ delete globalThis.window; delete globalThis.document })
  return calls
}

test('Mac MKV 入库前不向播放器提供原始视频，不并行启动媒体探测', async context=>{
  const calls = mockPlayer(context,true)
  const renderer = createRenderer({ createElement:()=>({}), insert(){}, remove(){}, parentNode(){}, nextSibling(){} })
  const app = renderer.createApp({setup(){
    const library = useLibraryVideo({ entry, source:entry.path, src:session().url },()=>{},
      {video:ref(null), playing:ref(false), failure:ref('')})
    assert.equal(library.mediaUrl.value,null)
    return ()=>h('div')
  }})
  app.mount({})
  app.unmount()
  assert.deepEqual(calls,[])
  const task = {state:'running',runId:'job',request:{mode:'remux'},session:session()}
  await convertVideo(task)
  assert.deepEqual(calls,['prepare_playback','probe','embedded_subtitles','commit_video'])
  assert.equal(task.openingUrl,'http://127.0.0.1/short.mp4')
  assert.equal(task.output.info.path,'/test/result.mp4')
})

test('26 GiB 视频验证失败时释放临时版本，禁止自动重编码和入库',async context=>{
  const calls = mockPlayer(context,false)
  const task = {state:'running',runId:'job',request:{mode:'remux'},session:session()}
  await assert.rejects(convertVideo(task),/已保留原文件/)
  assert.deepEqual(calls,['prepare_playback','probe','probe','release_playback'])
})
