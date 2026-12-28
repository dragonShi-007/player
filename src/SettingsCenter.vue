<script setup>
import { computed, inject, ref } from 'vue'
import { lyricModes } from './learning/karaoke.js'
import { musicOptions, orders, themes, visualizers } from './learning/music-player.js'
import { videoLibrarySize } from './learning/media-format.js'
import Icon from './Icon.vue'
import ScenePicker from './ScenePicker.vue'
import VideoDestination from './VideoDestination.vue'

const props = defineProps({
  desktop: Boolean, light: Boolean, busy: Boolean, shortcuts: Array,
  destination: Object, videos: Array, tracks: Number
})
defineEmits(['close', 'toggle-theme', 'configure', 'refresh', 'library'])
const scene = defineModel('scene', { type: String, required: true })
const followCover = defineModel('followCover', { type: Boolean, required: true })
const systemControls = defineModel('systemControls', { type: Boolean, required: true })
const lyricMode = defineModel('lyricMode', { type: String, required: true })
const cpuOnly = defineModel('cpuOnly', { type: Boolean, required: true })
const music = inject(musicOptions)
const tab = ref('appearance')
const tabs = [
  ['appearance', 'landscape', '外观'], ['playback', 'sliders', '播放'],
  ...(props.desktop ? [['ai', 'sparkle', '本地 AI'], ['storage', 'folder', '存储']] : []),
  ['keys', 'keyboard', '快捷键']
]
const title = computed(() => tabs.find(([id]) => id === tab.value)[2])
const size = computed(() => videoLibrarySize(props.videos))
</script>

<template>
  <div class="preferences">
    <nav aria-label="设置分类">
      <h2><img src="./assets/daowave.svg" width="28" height="28" alt="" />设置</h2>
      <button v-for="[id, icon, name] in tabs" :key="id" :aria-pressed="id === tab" @click="tab = id">
        <Icon :name="icon" :size="18" />{{ name }}
      </button>
    </nav>
    <section class="preferences-body">
      <div class="dialog-title">
        <h2>{{ title }}</h2>
        <button title="关闭设置" aria-label="关闭设置" @click="$emit('close')"><Icon name="close" /></button>
      </div>
      <div :key="tab" class="content">
        <template v-if="tab === 'appearance'">
          <strong>首页风景</strong>
          <ScenePicker v-model="scene" />
          <div class="row">
            <span>界面模式</span>
            <div class="modes" role="group" aria-label="界面模式">
              <button :aria-pressed="light" @click="!light && $emit('toggle-theme')"><Icon name="sun" :size="16" />浅色</button>
              <button :aria-pressed="!light" @click="light && $emit('toggle-theme')"><Icon name="moon" :size="16" />深色</button>
            </div>
          </div>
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
            <span>省电模式<small>减少播放动画，关闭频谱和封面模糊效果。</small></span>
            <input v-model="music.lowPower" type="checkbox" role="switch" />
          </label>
        </template>
        <template v-else-if="tab === 'ai'">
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
        <template v-else-if="tab === 'storage'">
          <div class="row">
            <span>视频库<small>{{ videos.length }} 部 · {{ size }}，含字幕、译文和播放记录</small></span>
            <button :disabled="busy" @click="$emit('library')">管理视频</button>
          </div>
          <VideoDestination :destination="destination" :busy="busy" @refresh="$emit('refresh')" />
          <div class="row"><span>我的歌单 · {{ tracks }} 首<small>音乐可引用原文件，也可以复制或移动到音乐库。</small></span></div>
        </template>
        <template v-else>
          <div v-for="[key, label] of shortcuts" :key="label" class="shortcut"><span>{{ label }}</span><kbd>{{ key }}</kbd></div>
        </template>
      </div>
    </section>
  </div>
</template>

<style scoped>
.preferences { display:grid; grid-template-columns:170px minmax(0,1fr); height:min(520px, 84vh); }
nav { padding:24px 14px; background:var(--bg); border-right:1px solid var(--line); }
nav h2 { display:flex; gap:11px; align-items:center; padding:4px 12px; margin:0 0 24px; }
nav button { width:100%; justify-content:start; gap:12px; padding:12px 14px; margin-bottom:5px; color:var(--secondary); }
button[aria-pressed=true], .row > button { background:var(--tint); color:var(--accent); font-weight:600; }
.preferences-body { display:flex; min-height:0; flex-direction:column; }
.dialog-title { padding:22px 24px 14px 30px; margin:0; }
.content { overflow:auto; padding:0 30px 18px; scrollbar-width:thin; }
.content > strong { display:block; margin:4px 0 12px; }
.scene-picker { margin-bottom:8px; }
.row { display:flex; align-items:center; justify-content:space-between; gap:20px; margin:0; min-height:66px; padding:14px 0; }
.row + .row { border-top:1px solid var(--line); }
.row > button { flex:none; padding:9px 12px; }
small { display:block; color:var(--secondary); line-height:1.65; margin-top:5px; font-size:12px; }
select { width:auto; padding:8px 12px; font-size:13px; }
.modes { background:var(--hover); padding:3px; border-radius:10px; display:flex; }
.modes button { font-size:13px; padding:7px 12px; }
.modes button[aria-pressed=true] { background:var(--surface); box-shadow:0 1px 5px #17231c18; }
input[type=checkbox] { appearance:none; width:38px; height:22px; margin:0; border-radius:20px; background:var(--secondary); cursor:pointer; flex:none; padding:3px; }
input[type=checkbox]::after { display:block; content:''; width:16px; height:16px; background:white; border-radius:50%; box-shadow:0 1px 4px #0002; }
input:checked { background:var(--accent); }
input:checked::after { transform:translateX(16px); background:var(--on-primary); }
@media (max-width:650px) {
  .preferences { grid-template-columns:minmax(0,1fr); grid-template-rows:auto minmax(0,1fr); }
  nav { display:flex; padding:8px; border:0; overflow-x:auto; }
  nav h2, nav button svg { display:none; }
  nav button { flex:1 0 auto; margin:0; width:auto; padding:9px 8px; font-size:13px; justify-content:center; }
  .dialog-title { padding:12px 12px 6px 18px; }
  .content { padding:0 18px 18px; }
}
</style>
