<script setup>
import { computed, inject, ref, watch, onBeforeUnmount } from 'vue'
import { invoke, isTauri } from '@tauri-apps/api/core'
import { playbackOptions } from './learning/playback-options.js'
import { clock } from './learning/media-format.js'
import { neutral, playbackSample, frameRate } from './learning/video-tools.js'
import Icon from './Icon.vue'

const props = defineProps({ capture:Boolean, captioned:Boolean, capturing:Boolean, queue:Object, url:String, preview:Boolean, element:Object, chapters:Array, resolution:String, info:Object, current:Number, picture:Object })
const emit = defineEmits(['capture','sdr','seek','advance','panel'])
const { options } = inject(playbackOptions)
const open = ref(false), tab = ref('画面'), sample = ref({}), decoder = ref('')
const menus = computed(() => ['画面','信息', ...(props.queue?.items.length ? ['连播'] : []), ...(props.chapters.length ? ['章节'] : [])])
const panel = ref(null), filterFps = ref(0)
watch(panel, el => emit('panel',el))
watch([panel, tab], ([el, page]) => {
  if (el && page === '连播') el.querySelector('.episode[aria-current=true]')?.scrollIntoView({block:'nearest'})
}, {flush:'post'})
onBeforeUnmount(() => emit('panel', null))
const ranges = [['brightness','亮度',40,180],['contrast','对比度',40,180],['saturation','饱和度',0,200],['sharpness','锐度',0,100]]
watch([open, tab, () => props.url, () => props.info?.codec, () => props.element], ([active, page], _, cleanup) => {
  if (!active || page !== '信息' || !props.element) return
  const el = props.element
  let cancelled = false, previous
  decoder.value = ''
  filterFps.value = 0
  const reset = () => { previous = undefined }
  const update = () => {
    sample.value = previous = playbackSample(el, performance.now(), previous)
  }
  update()
  const timer = setInterval(update, 1000)
  el.addEventListener('seeking', reset)
  function probe() {
    invoke('video_decoder', { source:el.currentSrc || el.src, codec:props.preview ? '' : props.info?.codec || '' })
      .then(value => { if (!cancelled) decoder.value = value }).catch(() => {})
  }
  let probeTimer
  if (el.info?.version) {
    let sampling = false
    const report = name => { decoder.value = name && name !== 'no' ? name : 'libmpv 软件解码' }
    report(el.info.decoder)
    async function nativeStats() {
      if (sampling || el.closed) return
      sampling = true
      try {
        const stats = await el.surfaceCommand('statistics')
        if (cancelled || !stats) return
        report(stats.decoder)
        filterFps.value = stats.filterFps || 0
      } catch { /* The active session may have changed. */ }
      finally { sampling = false }
    }
    nativeStats()
    probeTimer = setInterval(nativeStats,1000)
  } else if (isTauri()) {
    probe()
    probeTimer = setInterval(probe, 5000)
  }
  cleanup(() => {
    clearInterval(probeTimer)
    cancelled = true
    clearInterval(timer)
    el.removeEventListener('seeking', reset)
  })
})
const frames = computed(() => {
  const { dropped, total } = sample.value
  if (total == null && dropped >= 0) return dropped + ' 帧 / 总数未知'
  return total > 0 && dropped >= 0 ? dropped + ' / ' + total + ' 帧（' + (100*dropped/total).toFixed(2) + '%）' : '未提供'
})
watch(open, (active, _, cleanup) => {
  if (!active) return
  const outside = e => { if (!e.target.closest('.video-tools')) open.value = false }
  document.addEventListener('pointerdown', outside, true)
  cleanup(() => document.removeEventListener('pointerdown', outside, true))
})
</script>
<template>
  <div class="video-tools" @keydown.esc.stop.prevent="open=false">
    <button title="画面、播放信息与章节" :aria-expanded="open" @click="open=!open"><Icon name="sliders"/></button>
    <div v-if="open" ref="panel" class="toolbox">
      <header>
        <button v-for="name in menus" :key="name" :aria-pressed="tab===name" @click="tab=name">{{ name }}</button>
        <div class="spacer"/><button title="关闭工具" @click="open=false"><Icon name="close" :size="16"/></button>
      </header>
      <template v-if="tab==='画面'">
        <label v-for="[key,title,min,max] in ranges" :key="key">{{ title }}
          <input type="range" :aria-label="title" v-model.number="picture[key]" :min="min" :max="max"
            :style="{'--fill':(picture[key]-min)/(max-min)*100+'%'}" @dblclick="picture[key]=neutral[key]">{{ picture[key] }}
        </label>
        <button @click="Object.assign(picture,neutral)">恢复原画</button>
        <div v-if="capture" style="display:flex;gap:6px;flex-wrap:wrap">
          <button :disabled="capturing" @click="emit('capture',false)">原画截图</button>
          <button :disabled="capturing || !captioned" @click="emit('capture',true)">带字幕截图</button>
          <button v-if="info?.dynamicRange && !preview" title="生成临时 SDR 兼容版，保留原片" @click="emit('sdr')">转为 SDR 播放</button>
        </div>
      </template>
      <template v-else-if="tab==='信息'">
        <dl class="diagnostic">
          <dt>解码分辨率</dt><dd>{{ resolution || '等待画面' }}</dd>
          <dt>源片像素格式</dt><dd>{{ info?.pixelFormat || '未提供' }} {{ info?.dynamicRange }}</dd>
          <dt>源文件编码</dt><dd>{{ info?.codec?.toUpperCase() || '未提供' }}</dd>
          <dt>文件平均码率</dt><dd>{{ info?.bitRate > 0 ? (info.bitRate/1e6).toFixed(2)+' Mbps' : '未提供' }}</dd>
          <template v-if="sample.bps"><dt>实时视频码率</dt><dd>{{ (sample.bps/1e6).toFixed(2) }} Mbps</dd></template>
          <dt>原始帧率</dt><dd>{{ frameRate(info) || '未提供' }}</dd>
          <template v-if="element?.gpu">
            <dt>滤镜输出帧率</dt><dd>{{ sample.paused ? '已暂停' : filterFps ? '约 '+filterFps.toFixed(2)+' fps' : '未提供' }}</dd>
          </template>
          <template v-else><dt>实时帧率</dt><dd>{{ sample.paused ? '已暂停' : sample.total == null ? '未提供' : sample.fps != null ? sample.fps.toFixed(1)+' fps' : '采样中…' }}</dd></template>
          <template v-if="element?.info?.output">
            <dt>画面输出</dt><dd>{{ {cocoa:'Cocoa / OpenGL',d3d11:'Direct3D 11',canvas:'兼容画布'}[element.info.output] }}</dd>
          </template>
          <dt>硬件解码</dt><dd>{{ decoder || '系统未提供状态' }}</dd>
          <dt>掉帧 / 总帧</dt><dd>{{ frames }}</dd>
        </dl>
        <small v-if="preview">兼容播放中，源文件参数可能与当前视频流不同。</small>
      </template>
      <template v-else-if="tab==='连播' && queue">
        <label>播放结束后<select v-model="options.videoOrder" aria-label="播放结束后">
          <option value="series">同剧下一集</option><option value="all">全部依次播放</option><option value="off">停止播放</option>
        </select></label>
        <div class="queue-title">{{ queue.name }} · {{ queue.items.length }} 项
          <button v-if="queue.next" @click="emit('advance',queue.next); open=false">下一集 <Icon name="nextSong" :size="14" /></button>
        </div>
        <button class="episode" v-for="(item,i) in queue.items" :key="item.id" :aria-current="i===queue.index"
          @click="emit('advance',item); open=false"><small>{{ i+1 }}</small>{{ item.name }}</button>
      </template>
      <template v-else>
        <button v-for="(c,i) in chapters" :key="i" class="chapter"
          :aria-current="current>=c.start && !(current>=chapters[i+1]?.start)"
          @click="emit('seek',c.start); open=false">{{ clock(c.start) }}　{{ c.title }}</button>
      </template>
    </div>
  </div>
</template>
<style scoped>
.video-tools { position:relative; }
.toolbox { position:absolute; bottom:calc(100% + 24px); right:-34px; z-index:5; width:min(356px,76vw); max-height:min(56vh,440px,var(--panel-limit,440px)); overflow:auto; padding:14px; background:#161922fa; border:1px solid #ffffff1f; border-radius:16px; box-shadow:0 14px 36px #0006; font-size:13px; }
header,label { display:flex; align-items:center; gap:8px; }
header { padding-bottom:8px; border-bottom:1px solid #ffffff1f; }
label { margin:12px 0; font-variant-numeric:tabular-nums; }
input { flex:1; min-width:55px; }
button[aria-pressed=true],button[aria-current=true] { color:var(--primary); background:#39f5c413; }
.chapter { width:100%; justify-content:start; text-align:left; overflow-wrap:anywhere; }
.diagnostic { display:grid; grid-template-columns:auto 1fr; gap:11px; margin:15px 3px 3px; }
dt,small { color:#b4b9c8; }
dd { margin:0; text-align:right; font-variant-numeric:tabular-nums; }
.episode { width:100%; text-align:left; justify-content:start; gap:12px; overflow-wrap:anywhere; }
.queue-title { display:flex; justify-content:space-between; align-items:center; color:var(--primary); margin-block:8px; }
select { margin-left:auto; }
</style>
