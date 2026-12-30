<script setup>
import { computed, inject, provide, ref, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { posterKey, posterQueue } from './learning/video-posters.js'
import { collection } from './useCollection.js'
import { clock } from './learning/media-format.js'
import { sceneFor } from './learning/appearance.js'
import Icon from './Icon.vue'
import VideoPoster from './VideoPoster.vue'
import MusicPlaylist from './MusicPlaylist.vue'

const props = defineProps({
  page:String, watching:Boolean, media:Object, playing:Boolean, desktop:Boolean, tracks:Array, videos:Array, busy:Boolean, light:Boolean, tasks:Number,
  unread:Boolean, collapsed:Boolean, scene:String, shortcut:String
})
const emit = defineEmits(['home','back','toggle','music','video','playlist','library','vault','track','select','ai','tasks','shortcuts','settings','theme','collapse','remove'])
const { lists, view, selected } = inject(collection)
const posters = posterQueue(id => invoke('video_poster', { id }))
provide(posterKey, posters)
watch(() => props.page, page => { if (page === 'vault') posters.clear() }, {flush:'sync'})
const sceneArt = computed(() => sceneFor(props.scene))
const query = ref(''), home = ref(null)
const results = computed(() => {
  const term = query.value.toLowerCase().trim()
  if (!term) return []
  return [...props.tracks.filter(t => [t.title,t.artist,t.album].join(' ').toLowerCase().includes(term))
    .map(t => ({ item:t, title:t.title, icon:'music', event:'track' })),
    ...props.videos.filter(v => v.name.toLowerCase().includes(term))
      .map(v => ({ item:v, title:v.name, icon:'film', event:'select' }))].slice(0,12)
})
watch(() => props.videos, () => { query.value = '' })
function openResult(result) {
  query.value = ''
  if (result.event === 'track') { view.value = 'all'; selected.value = '' }
  emit(result.event,result.item)
}
watch([() => props.page, selected], () => {
  query.value = ''
  home.value.scrollTop = 0
})
function start() {
  if (!props.tracks.length) return emit('music')
  view.value = 'all'
  selected.value = ''
  emit('track',props.tracks[Math.floor(Math.random()*props.tracks.length)])
}
</script>
<template>
  <div class="hub" :class="{watching}" :data-page="page">
    <aside v-if="!watching" class="rail">
      <div class="brand"><img src="./assets/daowave.svg" width="36" height="36" alt="" /><strong>DaoWave</strong></div>
      <nav class="links" aria-label="本地媒体">
        <button :aria-current="page === 'home' ? 'page' : null" title="首页" @click="home.scrollTop=0; query=''; emit('home')"><Icon name="home"/><span>首页</span></button>
        <button :aria-current="page === 'music' ? 'page' : null" title="打开我的本地歌单" @click="emit('playlist')"><Icon name="music"/><span>我的歌单</span></button>
        <button v-if="desktop" :aria-current="page === 'videos' ? 'page' : null" title="打开视频库" :disabled="busy" @click="emit('library')"><Icon name="film"/><span>视频库</span></button>
        <button v-if="desktop" :aria-current="page === 'vault' ? 'page' : null" title="打开隐私库" :disabled="busy" @click="emit('vault')"><Icon name="lock"/><span>隐私库</span></button>
      </nav>
      <nav v-if="desktop && page !== 'vault'" class="links tools" aria-label="工具">
        <small>工具</small>
        <button title="本地 AI 安装与设置" :disabled="busy" @click="emit('ai')"><Icon name="sparkle"/><span>本地 AI</span></button>
        <button title="后台任务" class="task-button" @click="emit('tasks')"><Icon name="tasks"/><span>后台任务</span><b v-if="tasks">{{ tasks }}</b><i v-if="unread"></i></button>
      </nav>
      <nav v-if="lists.length" class="links custom" aria-label="自建歌单">
        <small>自建歌单</small>
        <button v-for="list in lists" :key="list.name" :class="{ here:page==='music' && view==='lists' && selected===list.name }" @click="emit('playlist', list.name)"><Icon name="list" :size="17"/><span>{{ list.name }}</span></button>
      </nav>
      <div class="offline"><Icon name="shield" :size="17" />本地播放</div>
    </aside>
    <main class="hub-body" ref="home">
      <div :key="page" class="hub-inner">
        <div v-if="page === 'vault'" v-show="!watching" class="hub-top">
          <button class="back-link" @click="emit('back')"><Icon name="arrow" :size="15"/>返回</button>
        </div>
        <div v-else class="hub-top">
          <button v-if="page !== 'home' || media" class="back-link" @click="emit('back')"><Icon name="arrow" :size="15"/>{{ media ? '返回播放' : '返回首页' }}</button>
          <button v-if="media" :title="playing ? '暂停播放' : '继续播放'" @click="emit('toggle')"><Icon :name="playing?'pause':'play'" :size="17"/></button>
          <div v-if="page === 'home'" class="search" @focusout="!$event.currentTarget.contains($event.relatedTarget) && (query='')">
            <label><Icon name="find" :size="18"/><input type="search" v-model="query" aria-label="搜索本地媒体" placeholder="搜索歌曲、歌手、专辑或视频" @keydown.esc="query=''" @keydown.enter="results.length && openResult(results[0])"/></label>
            <section v-if="query.trim()">
              <button v-for="(result,index) in results" :key="index" @pointerdown.prevent @click="openResult(result)"><Icon :name="result.icon"/>{{ result.title }}</button>
              <p v-if="!results.length">本地媒体库中没有匹配的内容</p>
            </section>
          </div>
          <div class="spacer"></div>
          <button title="快捷键" @click="emit('shortcuts')"><Icon name="keyboard"/></button>
          <button :title="light ? '切换到深色模式' : '切换到浅色模式'" @click="emit('theme')"><Icon :name="light?'moon':'sun'"/></button>
          <button title="设置" aria-label="设置" @click="emit('settings')"><Icon name="settings"/></button>
        </div>
        <slot v-if="page !== 'home'" />
        <template v-else>
        <section class="sound-stage" :class="{ pulse: scene==='pulse' }">
          <img :src="sceneArt.image" alt="" />
          <div v-if="scene==='pulse'" class="turntable" aria-hidden="true">
            <i class="orbit"></i><div class="record"><div class="print"><span></span></div></div>
            <i class="orbit near"></i><i class="star one">✦</i><i class="star two">✦</i>
          </div>
          <div class="stage-copy">
            <div class="eyebrow"><Icon name="equalizer" :size="21"/> DAOWAVE</div>
            <h1>{{ sceneArt.title }}<span v-if="scene==='pulse'">.</span></h1>
            <p>本地音乐与视频 · 同步歌词与双语字幕</p>
            <div class="hub-play">
              <button class="primary open-audio" :disabled="busy" @click="start"><Icon :name="tracks.length?'shuffle':'music'" :size="18" />{{ tracks.length?'随机听歌':'打开音乐' }}</button>
              <button class="open-video" :disabled="busy" :title="'打开本地视频 · '+shortcut" @click="emit('video')"><Icon name="play" :size="17"/>打开视频</button>
            </div>
          </div>
        </section>
        <p class="hint">{{ desktop ? '普通视频播放成功后会移入视频库，转码成功后仅保留兼容版。可从视频库将视频移入隐私库。' : '可拖入本地音乐、视频或字幕文件' }}</p>
        <section class="quick">
          <h2>我的媒体</h2>
          <div class="shelves" :class="{ pair:!desktop }">
            <button class="shelf songs" @click="emit('playlist')">
              <div class="mini"><i></i><Icon name="music" :size="32"/></div>
              <span><strong>我的歌单</strong><small>{{ tracks.length }} 首歌曲</small></span><Icon name="arrow" :size="16"/>
            </button>
            <button v-if="desktop" class="shelf films" @click="emit('library')" :disabled="busy">
              <div class="mini"><i></i><Icon name="play" :size="32"/></div>
              <span><strong>视频库</strong><small>{{ videos.length }} 部视频</small></span><Icon name="arrow" :size="16"/>
            </button>
            <button v-if="desktop" class="shelf private" @click="emit('vault')" :disabled="busy">
              <div class="mini"><i></i><Icon name="lock" :size="30"/></div>
              <span><strong>隐私库</strong><small>加密存储</small></span><Icon name="arrow" :size="16"/>
            </button>
            <button v-else class="shelf films" @click="emit('settings')">
              <div class="mini"><Icon name="equalizer" :size="32"/></div><span><strong>播放设置</strong><small>音效与字幕</small></span><Icon name="arrow" :size="16"/>
            </button>
          </div>
        </section>
        <button v-if="desktop && videos.length" class="recent-video" :disabled="busy" @click="emit('select', videos[0])">
          <VideoPoster :item="videos[0]" />最近播放<strong>{{ videos[0].name }}</strong>
          <span>{{ videos[0].position ? '继续观看 · ' + clock(videos[0].position) : '从头播放' }}</span>
          <progress v-if="videos[0].duration" :value="videos[0].position || 0" :max="videos[0].duration" aria-label="播放进度"/>
        </button>
        <MusicPlaylist v-if="tracks.length && !collapsed" :tracks="tracks" :busy="busy" standalone @close="emit('collapse')" @select="emit('track',$event)" @import="emit('music')" @remove="emit('remove',$event)"/>
        </template>
      </div>
    </main>
  </div>
</template>
