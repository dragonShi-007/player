<script setup>
import { computed, ref, watch } from 'vue'
import { clock } from './learning/media-format.js'
import { neutral, sourceStats } from './learning/video-tools.js'
import Icon from './Icon.vue'

const props = defineProps({ element:Object, chapters:Array, resolution:String, info:Object, current:Number, picture:Object })
const emit = defineEmits(['seek'])
const open = ref(false), tab = ref('画面'), frames = ref('')
const menus = computed(() => ['画面','信息', ...(props.chapters.length ? ['章节'] : [])])
const stats = computed(() => sourceStats(props.info))
const ranges = [['brightness','亮度',40,180],['contrast','对比度',40,180],['saturation','饱和度',0,200],['sharpness','锐度',0,100]]
watch([open, tab], ([active, page], _, cleanup) => {
  if (!active || page !== '信息') return
  const update = () => {
    const el = props.element
    const data = el?.getVideoPlaybackQuality?.()
    const total = data?.totalVideoFrames ?? el?.webkitDecodedFrameCount
    const dropped = data?.droppedVideoFrames ?? el?.webkitDroppedFrameCount
    frames.value = total > 0 && dropped >= 0 ? dropped + ' / ' + total + ' 帧（' + (100*dropped/total).toFixed(2) + '%）' : '当前解码器未提供'
  }
  update()
  const timer = setInterval(update, 1000)
  cleanup(() => clearInterval(timer))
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
    <div v-if="open" class="toolbox">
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
      </template>
      <template v-else-if="tab==='信息'">
        <p>解码分辨率　{{ resolution || '等待画面' }}</p>
        <p v-if="stats">源文件　{{ stats }}</p>
        <p>掉帧 / 总帧　{{ frames }}</p>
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
.toolbox { position:absolute; bottom:calc(100% + 24px); right:-34px; z-index:5; width:min(310px,72vw); max-height:48vh; overflow:auto; padding:14px; background:#161922fa; border:1px solid #ffffff1f; border-radius:16px; box-shadow:0 14px 36px #0006; font-size:13px; }
header,label { display:flex; align-items:center; gap:8px; }
header { padding-bottom:8px; border-bottom:1px solid #ffffff1f; }
label { margin:12px 0; font-variant-numeric:tabular-nums; }
input { flex:1; min-width:55px; }
button[aria-pressed=true],button[aria-current=true] { color:var(--primary); background:#39f5c413; }
.chapter { width:100%; justify-content:start; text-align:left; overflow-wrap:anywhere; }
</style>
