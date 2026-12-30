import test from 'node:test'
import assert from 'node:assert/strict'
import { episode, videoGroups, videoQueue } from '../../src/learning/video-queue.js'
import { playbackPreferences } from '../../src/learning/playback-options.js'
import { safeCaptionBox, playbackSample, frameRate } from '../../src/learning/video-tools.js'
import { newStats, recordListening, rankings, listeningInterval } from '../../src/learning/listening.js'

const videos = ['山海 第二季 第三集.mp4','山海.S01E10.mov','山海 EP02.mkv','电影 2025.mp4','山海 第十二集.mp4']
  .map((name,i)=>({name,id:String(i)}))

test('匹配不同季集格式并按数字排序，不改变原视频库的顺序',()=>{
  const {series} = videoGroups(videos)
  assert.equal(series.length,1)
  assert.deepEqual(series[0].items.map(i=>i.id),['2','1','4','0'])
  assert.equal(videos[0].id,'0')
  assert.equal(episode('山海 第 ２ 季 第 ２１ 话.mp4').number,21)
  assert.equal(episode('山海 - 08.mp4').number,8)
  assert.equal(episode('山海.02.mp4').number,2)
  for (const name of ['电影 2025.mp4','01.mp4','S01E01.mp4','第十集.mp4','电影.1080p.mkv']) assert.equal(episode(name),null)
})

test('默认只连播同剧，支持全库、关闭和手动选集，到末尾停止',()=>{
  const groups = videoGroups(videos)
  const mode = playbackPreferences({}).videoOrder
  assert.equal(mode,'series')
  assert.equal(videoQueue(groups,'2',mode).next.id,'1')
  assert.equal(videoQueue(groups,'2',mode).autoplay,true)
  for (const id of ['0','3','missing']) assert.equal(videoQueue(groups,id,mode).autoplay,false)
  assert.equal(videoQueue(groups,'2','off').autoplay,false)
  assert.equal(videoQueue(groups,'2','off').items.length,4)
  assert.equal(videoQueue(groups,groups.all[0].id,'all').autoplay,true)
  assert.equal(videoQueue(groups,groups.all.at(-1).id,'all').autoplay,false)
  assert.equal(videoQueue(groups,'missing','all').autoplay,false)
})

test('字幕安全区保留自定高度，遇控制栏或工具面板上移，空间不足时缩小',()=>{
  const screen = {top:100,bottom:600,height:500}
  const header = {bottom:140}
  assert.equal(safeCaptionBox(screen,null,null,6,60).bottom,'30px')
  assert.equal(safeCaptionBox(screen,header,{top:510},6,60).bottom,'100px')
  assert.equal(safeCaptionBox(screen,header,{top:300},6,60).bottom,'310px')
  assert.deepEqual(safeCaptionBox(screen,header,{top:300},60,200),{bottom:'310px',transform:'scale(0.7)'})
})

test('实时帧率按显示帧数与实际时间计算，实时视频码率按媒体时间计算',()=>{
  const el = {currentTime:1, playbackRate:2, webkitVideoDecodedByteCount:1000,
    getVideoPlaybackQuality:()=>({totalVideoFrames:50,droppedVideoFrames:1})}
  const first = playbackSample(el,1000)
  assert.equal(first.fps,undefined)
  el.currentTime=3
  el.webkitVideoDecodedByteCount+=500000
  el.getVideoPlaybackQuality=()=>({totalVideoFrames:100,droppedVideoFrames:3})
  const next = playbackSample(el,2000,first)
  assert.equal(next.fps,48)
  assert.equal(next.bps,2000000)
  assert.equal(frameRate({frameRate:'30000/1001'}),'29.97 fps')
  assert.equal(frameRate({frameRate:'0/0'}),'')
})

test('暂停、跳转、缺少计数器或长时间挂起后不报告错误帧率',()=>{
  const el = {currentTime:0, playbackRate:1, webkitDecodedFrameCount:0, webkitDroppedFrameCount:0}
  const first = playbackSample(el,0)
  el.currentTime = 1
  el.webkitDecodedFrameCount = 24
  assert.equal(playbackSample(el,1000,first).fps,24)
  for (const change of [{paused:true},{seeking:true},{currentTime:40},{webkitDecodedFrameCount:undefined}]) {
    assert.equal(playbackSample({...el,...change},1000,first).fps,undefined)
  }
  assert.equal(playbackSample(el,8000,first).fps,undefined)
})

test('听歌时长排除暂停、缓冲、切歌和跳转',()=>{
  const listeningDelta = (a,b) => listeningInterval(a,b).ms
  const last = {position:1, playing:true, id:1, at:1000}
  const now = {position:2, playing:true, id:1, at:2000}
  assert.equal(listeningDelta(last,now),1000)
  assert.equal(listeningDelta({...last,playing:false},now),0)
  assert.equal(listeningDelta(last,{...now,position:1.2}),200)
  for (const change of [{id:2},{position:1},{position:0},{position:59},{at:900}]) {
    assert.equal(listeningDelta(last,{...now,...change}),0)
  }
})

test('播放进度间歇更新时补足前一段少计的时间，不累计缓冲时间',()=>{
  const first = {position:0, playing:true, id:1, at:0}
  const second = {...first,position:.25,at:380}
  const a = listeningInterval(first,second)
  const b = listeningInterval({...second,credit:a.credit},{...first,position:.75,at:750})
  assert.equal(a.ms+b.ms,750)
  assert.equal(b.credit,0)
  assert.equal(listeningInterval(first,{...second,at:90000}).credit,500)
})

test('统计按本地午夜拆分，年度歌曲按歌名和歌手合并，歌手按总时长排行',()=>{
  const years = new Map()
  const when = new Date(2026,0,1,0,0,2).getTime()
  const track = {title:'晨曦',artist:'甲',path:'/private/music.mp3'}
  recordListening(years,track,when,5000)
  recordListening(years,track,when+2000,2000)
  recordListening(years,{...track,artist:'乙'},when+7000,5000)
  recordListening(years,{...track,title:'薄暮'},when+10000,3000)
  assert.equal(years.get('2025').days.get('2025-12-31'),3000)
  const {days,songs} = years.get('2026')
  const json = JSON.stringify({days:[...days],songs:[...songs]})
  assert.ok(!json.includes(track.path))
  const restored = newStats(JSON.parse(json))
  assert.equal(restored.days.get('2026-01-01'),12000)
  const result = rankings(restored)
  assert.deepEqual(result.artists,[{title:'甲',ms:7000},{title:'乙',ms:5000}])
  assert.deepEqual(result.songs.map(song=>song.ms),[5000,4000,3000])
  assert.equal(result.total,12000)
  assert.equal(rankings(newStats({songs:[['bad',1],['[]',1],null]})).total,0)
})
