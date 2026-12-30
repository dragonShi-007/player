<script setup>
import { ref, watch } from 'vue'
import Icon from './Icon.vue'
import KaraokeDisplay from './KaraokeDisplay.vue'
import { clock } from './learning/media-format.js'

const props = defineProps({ song:Object, rows:Array, language:String, playing:Boolean, current:Number, duration:Number, pinned:Boolean })
const emit = defineEmits(['control','pin','close','drag'])
const preview = ref(null)
watch(() => props.song.title, () => { preview.value = null })
function seek() {
  if (preview.value != null) emit('control',{seek:preview.value})
  preview.value = null
}
</script>

<template>
  <main class="mini" aria-label="迷你播放器" @mousedown="emit('drag',$event)">
    <img v-if="song.cover" class="wash" :src="song.cover" alt="" draggable="false" />
    <div class="cover">
      <img v-if="song.cover" :src="song.cover" alt="" draggable="false" />
      <img v-else src="./assets/daowave.svg" alt="" draggable="false" />
    </div>
    <div class="details">
      <header>
        <strong :title="song.title">{{ song.title }}</strong>
        <button :title="pinned ? '取消置顶' : '窗口置顶'" :aria-pressed="pinned" @click="emit('pin')"><Icon name="pin" :size="15" /></button>
        <button title="切换到桌面歌词" @click="emit('control','lyrics')"><Icon name="desktop" :size="16" /></button>
        <button class="back" title="返回主窗口" aria-label="返回主窗口" @click="emit('close')"><Icon name="dock" :size="15" />返回</button>
      </header>
      <small :title="song.artist">{{ song.artist || '未知歌手' }}</small>
      <KaraokeDisplay :rows="rows" :language="language" desktop mode="ktv" />
    </div>
    <footer>
      <button title="上一首" @click="emit('control','previous')"><Icon name="previousSong" :size="17"/></button>
      <button class="play" :title="playing?'暂停':'播放'" @click="emit('control','toggle')"><Icon :name="playing?'pause':'play'" :size="18"/></button>
      <button title="下一首" @click="emit('control','next')"><Icon name="nextSong" :size="17"/></button>
      <time>{{ clock(preview ?? current) }}</time>
      <input aria-label="迷你播放进度" type="range" min="0" :max="duration" step=".1" :disabled="!duration" :value="preview ?? current"
        :style="{'--fill':(duration ? Math.min(100,(preview ?? current)*100/duration) : 0)+'%'}"
        @input="preview=Number($event.target.value)" @change="seek" @pointercancel="preview=null" />
      <time>{{ clock(duration) }}</time>
    </footer>
  </main>
</template>

<style scoped>
.mini {
  --accent:#76f4cb; --primary:var(--accent); --sung-color:var(--accent); --unsung:#b4c8c9; --translation:#c0cccf;
  position:relative; isolation:isolate; overflow:hidden; cursor:move; user-select:none;
  display:grid; height:100%; grid-template-columns:86px minmax(0,1fr); grid-template-rows:86px minmax(0,1fr);
  gap:10px 14px; padding:13px 16px 10px 13px; border-radius:18px; border:1px solid #ffffff2b;
  color:#fafdfd; background:radial-gradient(ellipse at 12% 0%,#204541,transparent 74%),#10151b;
}
.wash { position:absolute; inset:0; width:100%; height:100%; object-fit:cover; z-index:-1; filter:blur(30px) saturate(1.5); opacity:.22; pointer-events:none; }
.cover { overflow:hidden; border-radius:12px; background:#101619; box-shadow:0 4px 14px #0004; }
.cover img { width:100%; height:100%; object-fit:cover; }
header,footer { display:flex; align-items:center; }
header { height:26px; gap:2px; }
strong,small,.mini :deep(.karaoke-line > span) { min-width:0; white-space:nowrap; overflow:hidden; text-overflow:ellipsis; }
strong { flex:1; font-size:16px; margin-right:4px; }
small { display:block; height:21px; font-size:12px; line-height:19px; color:#c4d1d4; }
.karaoke-display { overflow:hidden; height:39px; justify-content:center; font-size:14px; line-height:1.25; }
.karaoke-display :deep(.translation) { font-size:12px; margin-top:2px; }
.karaoke-display :deep(.waiting) { font-size:12px; color:var(--unsung); }
button { width:26px; height:26px; padding:0; border-radius:50%; color:#dce7e8; }
button:hover:not(:disabled) { color:white; background:#ffffff1c; }
button[aria-pressed=true] { color:var(--accent); }
.back { width:auto; padding:0 10px; margin-left:4px; gap:4px; font-size:12px; border-radius:16px; background:#ffffff12; }
footer { grid-column:1/-1; gap:7px; }
footer button { width:30px; height:30px; flex:none; }
.play, .play:hover:not(:disabled) { background:var(--accent); color:#09221a; width:34px; height:34px; }
.play:hover { filter:brightness(1.09); }
time { font-size:11px; color:#e1ebec; font-variant-numeric:tabular-nums; margin-left:6px; }
time:last-child { color:#b2c0c4; margin-left:0; }
footer input[type="range"] { flex:1; min-width:0; background-size:100% 3px; }
footer input[type="range"]::-webkit-slider-thumb { width:9px; height:9px; background:var(--accent); }
</style>
