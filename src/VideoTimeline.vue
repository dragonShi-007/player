<script setup>
import { onBeforeUnmount, ref, watch } from 'vue'
import { clock } from './learning/media-format.js'

const props = defineProps({ url:String, current:Number, duration:Number, chapters:Array })
defineEmits(['seek'])
const hover = ref(null), preview = ref(null), ready = ref(false)
let timer
function move(event) {
  if (event.buttons || !props.duration || !props.url || event.pointerType === 'touch') return
  const {left,width} = event.currentTarget.getBoundingClientRect()
  const x = Math.max(0,Math.min(width,event.clientX-left))
  const time = props.duration * x / width
  let title = ''
  for (const chapter of props.chapters) {
    if (chapter.start > time) break
    title = chapter.title
  }
  hover.value = {time,x:Math.max(87,Math.min(width-87,x)),title}
  clearTimeout(timer)
  timer = setTimeout(() => {
    const el = preview.value
    if (!el) return
    if (!el.hasAttribute('src')) el.src = props.url
    else if (el.readyState >= 1) seekPreview()
  }, 130)
}
function seekPreview() {
  if (hover.value && preview.value) preview.value.currentTime = Math.min(hover.value.time,Math.max(0,props.duration-.1))
}
function close() {
  clearTimeout(timer)
  if (preview.value?.hasAttribute('src')) {
    preview.value.removeAttribute('src')
    preview.value.load()
  }
  ready.value = false
  hover.value = null
}
watch(() => props.url, close)
onBeforeUnmount(close)
defineExpose({close})
</script>
<template>
  <div class="scrub" @pointermove="move" @pointerdown="close" @pointerleave="close" @pointercancel="close">
    <input class="timeline" type="range" min="0" :max="duration" step="0.01" :value="current" :disabled="!duration" aria-label="播放进度"
      :style="{ '--fill': (duration ? current / duration * 100 : 0)+'%' }" @input="$emit('seek',Number($event.target.value))" />
    <i v-for="(c,i) of chapters" :key="i" :style="{left:c.start/duration*100+'%'}" />
    <div v-if="hover" class="sample" :style="{left:hover.x+'px'}">
      <video ref="preview" controlslist="nodownload noremoteplayback" v-show="ready" muted playsinline preload="metadata" disablePictureInPicture disableRemotePlayback
        x-webkit-airplay="deny" @loadedmetadata="seekPreview" @seeked="ready=true" @loadeddata="ready=true" @error="ready=false"/>
      {{ clock(hover.time) }} {{ hover.title }}
    </div>
  </div>
</template>
<style scoped>
.scrub { position:relative; }
i { position:absolute; top:9px; width:2px; height:4px; background:#13151c; pointer-events:none; }
.sample { position:absolute; bottom:100%; transform:translateX(-50%); pointer-events:none; width:164px; padding:4px; background:#14171ff5; text-align:center; font-size:12px; font-variant-numeric:tabular-nums; border:1px solid #ffffff24; border-radius:10px; white-space:nowrap; text-overflow:ellipsis; overflow:hidden; box-shadow:0 6px 25px #0004; z-index:4; }
video { display:block; width:100%; height:87px; object-fit:contain; border-radius:7px; margin-bottom:4px; }
</style>
