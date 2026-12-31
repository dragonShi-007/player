<script setup>
import { showPerformance } from './ui-performance.js'
import { computed, inject, ref } from 'vue'
import { lyricModes } from './learning/karaoke.js'
import { musicOptions, orders, themes, visualizers } from './learning/music-player.js'
import { videoLibrarySize } from './learning/media-format.js'
import { playbackOptions, captionStyle, playbackPreferences } from './learning/playback-options.js'
import { fonts } from './learning/lyric-window.js'
import Maintenance from './Maintenance.vue'
import VideoEngine from './VideoEngine.vue'
import AudioSettings from './AudioSettings.vue'
import Icon from './Icon.vue'
import ScenePicker from './ScenePicker.vue'
import DataManagement from './DataManagement.vue'
import LibraryStorage from './LibraryStorage.vue'
import VideoDestination from './VideoDestination.vue'

const props = defineProps({
  visible: Boolean, desktop: Boolean, light: Boolean, busy: Boolean, shortcuts: Array,
  destination: Object, videos: Array, tracks: Number,
  protectedIds: Array, working: Boolean, activeMedia: Boolean, writing: Boolean
})
defineEmits(['restored', 'writing', 'close', 'toggle-theme', 'configure', 'refresh', 'library'])
const scene = defineModel('scene', { type: String, required: true })
const followCover = defineModel('followCover', { type: Boolean, required: true })
const systemControls = defineModel('systemControls', { type: Boolean, required: true })
const lyricMode = defineModel('lyricMode', { type: String, required: true })
const enhance = defineModel('enhance', { type:Boolean, required:true })
const cpuOnly = defineModel('cpuOnly', { type: Boolean, required: true })
const music = inject(musicOptions)
const { options, sleep, minutesLeft } = inject(playbackOptions)
const tab = ref('appearance')
const tabs = [
  ['appearance', 'landscape', '外观'], ['playback', 'sliders', '播放'],
  ['sound', 'equalizer', '音效'], ['video', 'captions', '视频字幕'],
  ...(props.desktop ? [['ai', 'sparkle', '本地 AI'], ['storage', 'folder', '存储'], ['maintenance', 'shield', '组件与诊断']] : []),
  ['keys', 'keyboard', '快捷键']
]
const title = computed(() => tabs.find(([id]) => id === tab.value)[2])
const size = computed(() => videoLibrarySize(props.videos))
</script>

<template>
  <div class="preferences">
    <nav aria-label="设置分类">
      <h2><img src="./assets/daowave.svg" width="28" height="28" alt="" />设置</h2>
      <button v-for="[id, icon, name] in tabs" :key="id" :disabled="writing" :aria-pressed="id === tab" @click="tab = id">
        <Icon :name="icon" :size="18" />{{ name }}
      </button>
    </nav>
    <section class="preferences-body">
      <div class="dialog-title">
        <h2>{{ title }}</h2>
        <button :disabled="writing" title="关闭设置" aria-label="关闭设置" @click="$emit('close')"><Icon name="close" /></button>
      </div>
      <div :key="tab" class="content">
        <template v-if="tab === 'appearance'">
          <strong>首页背景</strong>
          <ScenePicker v-model="scene" />
          <div class="row">
            <span>界面模式</span>
            <div class="modes" role="group" aria-label="界面模式">
              <button :aria-pressed="light" @click="!light && $emit('toggle-theme')"><Icon name="sun" :size="16" />浅色</button>
              <button :aria-pressed="!light" @click="light && $emit('toggle-theme')"><Icon name="moon" :size="16" />深色</button>
            </div>
          </div>
          <label class="row">
            <span>流动光影<small>随专辑封面配色缓慢流动，暂停播放时静止。省电及纯黑模式下关闭。</small></span>
            <input v-model="music.motion" type="checkbox" role="switch" />
          </label>
          <label class="row">音乐播放主题
            <select v-model="music.theme"><option v-for="(name, id) in themes" :key="id" :value="id">{{ name }}</option></select>
          </label>
          <label class="row">
            <span>跟随专辑封面配色<small>调节标题栏、歌单、歌词和经典黑胶的色彩。纯黑主题除外。</small></span>
            <input v-model="followCover" type="checkbox" role="switch" />
          </label>
        </template>
        <template v-else-if="tab === 'playback'">
          <label class="row">
            <span>系统媒体控制<small>允许媒体键和耳机控制播放。系统可能在锁屏显示标题和封面。</small></span>
            <input v-model="systemControls" type="checkbox" role="switch" />
          </label>
          <label class="row">
            <span>睡眠定时<small>{{ sleep ? '剩余 ' + minutesLeft + ' 分钟' : '到时关闭当前媒体，后台任务继续。' }}</small></span>
            <select v-model.number="sleep" aria-label="睡眠定时"><option :value="0">关闭</option><option v-for="m in [1, 10, 15, 30, 45, 60, 90, 120]" :key="m" :value="m">{{ m }} 分钟</option></select>
          </label>
          <label class="row">音乐播放顺序
            <select v-model="music.order"><option v-for="(name, id) in orders" :key="id" :value="id">{{ name }}</option></select>
          </label>
          <label class="row">歌词显示
            <select v-model="lyricMode"><option v-for="(name, id) in lyricModes" :key="id" :value="id">{{ name }}</option></select>
          </label>
          <label class="row">音乐可视化
            <select v-model="music.visualizer"><option v-for="(name, id) in visualizers" :key="id" :value="id">{{ name }}</option></select>
          </label>
          <label class="row">
            <span>界面性能监测<small>显示界面刷新率和卡顿次数，仅本次启动有效。</small></span>
            <input v-model="showPerformance" type="checkbox" role="switch" />
          </label>
          <label class="row">
            <span>省电模式<small>减少播放动画，关闭频谱和封面模糊效果。</small></span>
            <input v-model="music.lowPower" type="checkbox" role="switch" />
          </label>
        </template>
        <template v-if="tab === 'sound'"><AudioSettings :desktop="desktop" /></template>
        <template v-if="tab === 'video'">
          <VideoEngine v-if="desktop" />
          <div class="subtitle-example">
            <div class="captions" :style="captionStyle(options)"><span>山间清风，水上明月</span></div>
          </div>
          <label class="row">字幕字体<select v-model="options.font"><option v-for="([label],id) in fonts" :key="id" :value="id">{{ label }}</option></select></label>
          <label v-for="[label,key,min,max] in [['字号','scale',70,180],['距底部','bottom',2,72],['背景不透明度','opacity',0,100]]" :key="key" class="row">
            {{ label }}<input type="range" :min="min" :max="max" :aria-label="label" v-model.number="options[key]" :style="{ '--fill': (options[key]-min)/(max-min)*100+'%' }" />{{ options[key] }}%
          </label>
          <div class="row">
            <label>文字颜色<input type="color" v-model="options.color" /></label>
            <label>背景颜色<input type="color" v-model="options.background" /></label>
            <button @click="Object.assign(options, playbackPreferences({videoEngine:options.videoEngine, bands:options.bands, normalize:options.normalize, fullGain:options.fullGain, transition:options.transition, seconds:options.seconds}))">恢复默认</button>
          </div>
        </template>
        <template v-if="tab === 'ai'">
          <label class="row">
            <span>智能断句、校时与复核<small>下次识别按词级时间校准。用 faster-whisper 识别分离后的人声时，会用同一模型对照原曲复核，耗时会增加。</small></span>
            <input v-model="enhance" type="checkbox" role="switch" />
          </label>
          <label class="row">
            <span>仅用 CPU 识别语音<small>从下一个任务生效。Apple Silicon 上的人声分离也会使用 CPU。</small></span>
            <input v-model="cpuOnly" type="checkbox" role="switch" />
          </label>
          <div class="row"><span>字幕与歌词<small>选择语言和本地识别、翻译模型。</small></span>
            <button :disabled="busy" @click="$emit('configure', false)">识别设置</button>
          </div>
          <div class="row"><span>模型管理中心<small>查看已安装的模型和硬件建议，下载或移除模型。</small></span>
            <button :disabled="busy" @click="$emit('configure', true)">管理模型</button>
          </div>
        </template>
        <template v-if="tab === 'storage'">
          <div class="row">
            <span>视频库<small>{{ videos.length }} 部 · {{ size }}，含字幕、译文和播放记录</small></span>
            <button :disabled="busy" @click="$emit('library')">管理视频</button>
          </div>
          <VideoDestination :destination="destination" :busy="busy" @refresh="$emit('refresh')" />
          <LibraryStorage v-if="visible" :busy="busy" :destination="destination" :tracks="tracks" @writing="$emit('writing', $event)" />
          <DataManagement :busy="busy" :working="working" :active-media="activeMedia" :protected-ids="protectedIds"
            @writing="$emit('writing', $event)" @restored="$emit('restored')" />
        </template>
        <Maintenance v-if="visible && tab === 'maintenance'" :busy="busy || working || activeMedia" @writing="$emit('writing',$event)" />
        <template v-if="tab === 'keys'">
          <div v-for="[key, label] of shortcuts" :key="label" class="shortcut"><span>{{ label }}</span><kbd>{{ key }}</kbd></div>
        </template>
      </div>
    </section>
  </div>
</template>

<style scoped>
.preferences { display:grid; grid-template-columns:170px minmax(0,1fr); height:min(520px, 84vh); }
nav { overflow:auto; padding:24px 14px; background:var(--bg); border-right:1px solid var(--line); }
nav h2 { display:flex; gap:11px; align-items:center; padding:4px 12px; margin:0 0 24px; }
nav button { width:100%; justify-content:start; gap:12px; padding:12px 14px; margin-bottom:5px; color:var(--secondary); }
button[aria-pressed=true], .row > button { background:var(--tint); color:var(--accent); font-weight:600; }
.preferences-body { display:flex; min-height:0; flex-direction:column; }
.dialog-title { padding:22px 24px 14px 30px; margin:0; }
.content { overflow:auto; padding:0 30px 18px; scrollbar-width:thin; }
.content > strong { display:block; margin:4px 0 12px; }
.scene-picker { margin-bottom:8px; }
.content :deep(.row) { display:flex; align-items:center; justify-content:space-between; gap:20px; margin:0; min-height:66px; padding:14px 0; }
.content :deep(.row + .row) { border-top:1px solid var(--line); }
.content :deep(.row > button) { flex:none; padding:9px 12px; }
.content :deep(small) { display:block; color:var(--secondary); line-height:1.65; margin-top:5px; font-size:12px; }
.content :deep(select) { width:auto; padding:8px 12px; font-size:13px; }
.modes { background:var(--hover); padding:3px; border-radius:10px; display:flex; }
.modes button { font-size:13px; padding:7px 12px; }
.modes button[aria-pressed=true] { background:var(--surface); box-shadow:0 1px 5px #17231c18; }
.content :deep(input[type=checkbox]) { appearance:none; width:38px; height:22px; margin:0; border-radius:20px; background:var(--secondary); cursor:pointer; flex:none; padding:3px; }
.content :deep(input[type=checkbox]::after) { display:block; content:''; width:16px; height:16px; background:white; border-radius:50%; box-shadow:0 1px 4px #0002; }
.content :deep(input:checked) { background:var(--accent); }
.content :deep(input:checked::after) { transform:translateX(16px); background:var(--on-primary); }
@media (max-width:650px) {
  .preferences { grid-template-columns:minmax(0,1fr); grid-template-rows:auto minmax(0,1fr); }
  nav { display:flex; flex-wrap:wrap; padding:8px; border:0; overflow-x:auto; }
  nav h2, nav button svg { display:none; }
  nav button { flex:1 0 auto; margin:0; width:auto; padding:9px 8px; font-size:13px; justify-content:center; }
  .dialog-title { padding:12px 12px 6px 18px; }
  .content { padding:0 18px 18px; }
}
</style>
