<script setup>
import { ref } from 'vue'
import Icon from './Icon.vue'
import KaraokeDisplay from './KaraokeDisplay.vue'
import { clock } from './learning/media-format.js'

defineProps({ song:Object, rows:Array, language:String, playing:Boolean, current:Number, duration:Number, pinned:Boolean })
const emit = defineEmits(['control','pin','close','drag','resize'])
const preview = ref(null)
function seek() {
  if (preview.value != null) emit('control',{seek:preview.value})
  preview.value = null
}
</script>
<template>
  <main class="mini" aria-label="迷你播放器" @mousedown="emit('drag',$event)" @keydown.esc="emit('close')">
    <div class="cover"><img :src="song.cover" v-if="song.cover" alt="" /><img v-else src="./assets/daowave.svg" alt="" /></div>
    <div class="body">
      <header>
        <strong :title="song.title">{{ song.title }}</strong>
        <button :title="pinned ? '取消置顶' : '窗口置顶'" :aria-pressed="pinned" @click="emit('pin')"><Icon name="pin" :size="15" /></button>
        <button title="切换到桌面歌词" @click="emit('control','lyrics')"><Icon name="desktop" :size="15" /></button>
        <button title="关闭迷你播放器" @click="emit('close')"><Icon name="close" :size="16" /></button>
      </header>
      <small>{{ song.artist || '未知歌手' }}</small>
      <KaraokeDisplay :rows="rows" :language="language" desktop mode="ktv" />
      <footer>
        <button title="上一首" @click="emit('control','previous')"><Icon name="previousSong" :size="16"/></button>
        <button class="play" :title="playing?'暂停':'播放'" @click="emit('control','toggle')"><Icon :name="playing?'pause':'play'" :size="17"/></button>
        <button title="下一首" @click="emit('control','next')"><Icon name="nextSong" :size="16"/></button>
        <small>{{ clock(preview ?? current) }} / {{ clock(duration) }}</small>
      </footer>
    </div>
    <input aria-label="迷你播放进度" type="range" min="0" :max="duration" step=".1" :disabled="!duration" :value="preview ?? current"
      :style="{'--fill':(duration ? (preview ?? current)*100/duration : 0)+'%'}"
      @input="preview=Number($event.target.value)" @change="seek" @pointercancel="preview=null" />
    <button class="handle" title="调整迷你播放器大小" @mousedown.left.stop="emit('resize')">◢</button>
  </main>
</template>
<style scoped>
.mini { --accent:#6bf7c8; --sung-color:var(--accent); --unsung:#b1c7c5; --translation:#e4edec; color:white; position:relative; height:100%; display:flex; align-items:center; gap:14px; padding:9px 14px 14px; border:1px solid #ffffff26; border-radius:17px; background:radial-gradient(ellipse at top left,#1e4144,transparent 65%),#11151bf7; cursor:move; user-select:none; }
.cover { width:min(24vw,70vh,128px); aspect-ratio:1; border-radius:12px; overflow:hidden; background:#101619; }
.cover img { width:100%; height:100%; object-fit:cover; }
.body { min-width:0; flex:1; }
header,footer { display:flex; align-items:center; gap:3px; }
button { padding:4px; color:inherit; width:24px; height:24px; }
strong,small,.mini :deep(.karaoke-line > span) { min-width:0; white-space:nowrap; overflow:hidden; text-overflow:ellipsis; }
strong { flex:1; font-size:15px; }
small { display:block; font-size:11px; color:#b7c7cc; }
.karaoke-display { margin:4px 0; height:30px; font-size:13px; line-height:1.15; justify-content:center; }
.karaoke-display :deep(.waiting) { font-size:12px; }
footer { gap:7px; }
footer small { margin-left:auto; font-variant-numeric:tabular-nums; }
button[aria-pressed=true] { color:var(--accent); }
.play { background:var(--accent); color:#102522; width:28px; height:28px; border-radius:50%; }
.handle { position:absolute; bottom:0; right:0; color:#ffffff55; cursor:nwse-resize; width:16px; height:15px; font-size:10px; }
input { position:absolute; width:calc(100% - 40px); bottom:0; left:18px; height:14px; }
@media (max-height:134px) { .karaoke-display { margin:1px 0; } }
</style>
