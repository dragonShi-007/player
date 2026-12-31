<script setup>
import VirtualCollection from './VirtualCollection.vue'
import { computed, inject, ref, watch } from 'vue'
import ListeningStats from './ListeningStats.vue'
import Icon from './Icon.vue'
import { collection } from './useCollection.js'
import { trackKey } from './learning/music-collection.js'

const props = defineProps({
  tracks: { type: Array, default: () => [] }, currentPath: String, busy: Boolean, standalone: Boolean, expanded: Boolean, cover: String,
  closeLabel: { type: String, default: '收起歌单' }
})
const emit = defineEmits(['select', 'import', 'remove', 'close'])
const { lists, view, selected, group, groups, scanning, change } = inject(collection)
const stats = ref(false)
const views = { all: '全部', lists: '歌单', album: '专辑', artist: '歌手' }
const query = ref(''), action = ref(''), title = ref(''), error = ref(''), adding = ref('')
const custom = computed(() => group.value && view.value === 'lists')
const match = text => text.toLocaleLowerCase().includes(query.value.trim().toLocaleLowerCase())
const shown = computed(() => {
  const tracks = group.value?.tracks ?? props.tracks
  return query.value.trim() ? tracks.filter(t => match([t.title, t.artist, t.album, t.name].join(' '))) : tracks
})
function tint(name) {
  let hue = 0
  for (const char of name || '') hue = (hue * 31 + char.codePointAt(0)) % 360
  return { '--hue':hue }
}
function shuffle() {
  if (shown.value.length) emit('select',shown.value[Math.floor(Math.random() * shown.value.length)])
}
watch([view, selected], () => { stats.value = false; query.value = action.value = adding.value = error.value = '' })
function form(mode) {
  action.value = mode
  title.value = mode === 'rename' ? selected.value : ''
  error.value = ''
}
function update(name, op, value) {
  try {
    change(name, op, value)
    if (op === 'create' && adding.value) change(value.trim(), 'add', adding.value)
    if (op === 'create' && !adding.value) selected.value = value.trim()
    form('')
    adding.value = ''
  } catch (e) { error.value = e.message }
}
</script>

<template>
  <section class="music-playlist" :class="{ standalone, expanded, sidebar:!expanded }" aria-label="本地音乐歌单">
    <header v-if="expanded" class="music-banner">
      <div class="record" aria-hidden="true"><div class="print"><span></span></div></div>
      <div class="banner-text">
        <div class="eyebrow"><Icon name="equalizer" :size="18"/> {{ group ? views[view] : 'DAOWAVE' }}</div>
        <h1 :title="group?.name">{{ group?.name || '我的歌单' }}</h1>
        <p>{{ group?.tracks.length ?? tracks.length }} 首歌曲 · {{ group?.detail || (group ? views[view] : lists.length + ' 个自建歌单') }}</p>
        <div class="banner-actions">
          <button v-if="shown.length && (view==='all' || group) && !stats && !action && !adding" class="primary" :disabled="busy" @click="shuffle"><Icon name="shuffle" :size="17"/>随机播放</button>
          <button :class="{primary:!tracks.length}" :disabled="busy" title="添加本地音乐" @click="emit('import')"><Icon name="import" :size="17"/>导入音乐</button>
        </div>
      </div>
    </header>
    <div v-else class="panel-tools music-playlist-header">
      <strong><Icon name="list" /> 我的歌单 <span>{{ tracks.length }}</span></strong>
      <div class="spacer" />
      <button :disabled="busy" title="添加本地音乐" aria-label="导入音乐" @click="emit('import')"><Icon name="import" :size="16" /><span>导入音乐</span></button>
      <button type="button" :title="closeLabel" :aria-label="closeLabel" @click="emit('close')"><Icon name="close" /></button>
    </div>
    <nav aria-label="音乐分类">
      <button v-for="(label,key) in views" :key="key" :aria-pressed="!stats && view === key" @click="stats=false; view = key; selected = ''; adding = ''; form('')">{{ label }}</button>
      <button :aria-pressed="stats" title="听歌统计" @click="stats=true">{{ expanded ? '听歌统计' : '统计' }}</button>
      <label v-if="expanded && !stats && !action && !adding && (group || view==='all')" class="collection-search">
        <Icon name="find" :size="17"/><input v-model="query" type="search" aria-label="搜索歌曲" placeholder="歌曲、歌手或专辑"/>
      </label>
    </nav>
    <div class="music-playlist-list">
      <ListeningStats v-if="stats" />
      <template v-else-if="action">
        <form @submit.prevent="update(selected, action, title)">
          <strong>{{ action === 'delete' ? '删除歌单「' + selected + '」？' : action === 'rename' ? '重命名歌单' : '新建歌单' }}</strong>
          <p v-if="action === 'delete'">保留全部音乐文件和歌词。</p>
          <input v-else v-model="title" maxlength="50" aria-label="歌单名称" placeholder="输入歌单名称" required />
          <div class="tools"><button type="button" @click="form('')">取消</button><button class="primary">{{ action === 'delete' ? '确认删除' : '保存' }}</button></div>
        </form>
      </template>
      <template v-else-if="adding">
        <div class="tools"><strong>添加到歌单</strong><button @click="adding = ''">返回</button></div>
        <button class="group" @click="form('create')">＋ 新建歌单</button>
        <button v-for="list in lists" :key="list.name" class="group" :disabled="list.paths.includes(adding)" @click="update(list.name, 'add', adding)">
          <span>{{ list.name }}</span>{{ list.paths.includes(adding) ? '已添加' : '＋' }}
        </button>
      </template>
      <template v-else-if="view !== 'all' && !group">
        <div class="tools">
          <input v-model="query" type="search" :placeholder="'搜索' + views[view]" :aria-label="'搜索' + views[view]" />
          <button v-if="view === 'lists'" @click="form('create')">＋ 新建歌单</button>
        </div>
        <p v-if="scanning && view !== 'lists'">正在读取本地音乐标签…</p>
        <div class="groups">
          <button v-for="g in groups.filter(g => match(g.name + (g.detail || '')))" :key="g.key" class="group" @click="selected = g.key">
            <i :class="view" :style="expanded ? tint(g.name) : undefined"><Icon :name="view === 'lists' ? 'list' : view === 'artist' ? 'artist' : 'disc'" /></i>
            <span>{{ g.name }}<small>{{ g.detail }}</small></span>{{ g.tracks.length }} 首
          </button>
        </div>
        <p v-if="!groups.length">{{ view === 'lists' ? '新建歌单后，在歌曲旁点 ＋ 添加。' : '导入音乐后可在这里浏览。' }}</p>
      </template>
      <template v-else>
        <div v-if="group" class="tools">
          <button title="返回分类" @click="selected = ''">‹ 返回</button><strong :title="group.name">{{ group.name }}</strong>
          <template v-if="custom"><button @click="form('rename')">重命名</button><button @click="form('delete')">删除</button></template>
        </div>
        <input v-if="!expanded && tracks.length > 10" v-model="query" type="search" aria-label="搜索歌曲" placeholder="歌曲、歌手或专辑" />
        <VirtualCollection v-if="shown.length" :items="shown" v-slot="{items:rows,start}">
          <div v-for="(track,index) in rows" :key="trackKey(track)" class="music-playlist-row" :class="{active: trackKey(track) === currentPath}">
            <button class="music-playlist-select" :disabled="busy" :title="'播放 ' + track.title" @click="emit('select', track)">
              <span class="music-playlist-index"><Icon v-if="trackKey(track) === currentPath" name="volume" :size="15" /><span v-else>{{ String(start+index+1).padStart(2,'0') }}</span></span>
              <span v-if="expanded" class="sleeve" :style="tint(track.album || track.title)">
                <img v-if="cover && trackKey(track) === currentPath" :src="cover" alt="" />
                <Icon v-else name="disc" :size="23"/>
                <Icon class="start" name="play" :size="17"/>
              </span>
              <span class="music-playlist-copy"><strong>{{ track.title }}</strong><small>{{ track.linked ? '引用 · ' : '' }}{{ expanded ? track.artist || '未知歌手' : [track.artist,track.album].filter(Boolean).join(' · ') || track.name }}</small></span>
              <span v-if="expanded" class="album-name">{{ track.album || '未知专辑' }}</span>
            </button>
            <template v-if="custom">
              <button title="上移" :disabled="start + index === 0 || !!query" @click="update(selected, 'up', trackKey(track))">↑</button>
              <button title="下移" :disabled="start + index === shown.length - 1 || !!query" @click="update(selected, 'down', trackKey(track))">↓</button>
              <button title="仅从此歌单移除" @click="update(selected, 'remove', trackKey(track))"><Icon name="close" :size="15" /></button>
            </template>
            <template v-else>
              <button title="添加到歌单" :aria-label="'添加到歌单 ' + track.title" @click="adding = trackKey(track)">＋</button>
              <button v-if="view === 'all'" class="music-playlist-remove" :disabled="busy" :title="'移出歌单 ' + track.title" @click="emit('remove', track)"><Icon name="trash" :size="15" /></button>
            </template>
          </div>
        </VirtualCollection>
        <div v-if="!tracks.length" class="music-playlist-empty"><Icon v-if="expanded" name="music" :size="36"/><strong>歌单还是空的</strong><button v-if="!expanded" class="primary" :disabled="busy" @click="emit('import')">导入音乐</button></div>
        <p v-else-if="!shown.length">{{ custom && !query ? '从全部歌曲旁点 ＋ 添加，离线歌曲会暂时隐藏。' : '没有匹配的歌曲' }}</p>
      </template>
      <p v-if="error" role="alert">{{ error }}</p>
    </div>
  </section>
</template>

<style scoped>
.music-playlist-row { margin:0; min-width:0; }
nav,.tools,.group { display:flex; align-items:center; gap:4px; }
nav { padding:5px 9px; border-bottom:1px solid var(--line); }
nav button,.tools button,.music-playlist-row>button:not(.music-playlist-select) { padding:7px 5px; white-space:nowrap; }
nav button { flex:1; color:var(--secondary); font-size:13px; }
nav [aria-pressed=true],.tools button:not(.primary),.group i { background:var(--tint); color:var(--accent); }
.tools { justify-content:space-between; font-size:12px; margin-bottom:8px; }
.tools strong,.group span { min-width:0; overflow:hidden; text-overflow:ellipsis; white-space:nowrap; }
input { min-width:0; width:100%; padding:8px; border-radius:8px; background:var(--hover); border:1px solid var(--line); font-size:13px; }
form,.groups { display:grid; gap:8px; }
form { padding:6px; }
.groups { grid-template-columns:repeat(auto-fill,minmax(min(100%,204px),1fr)); }
.group { width:100%; justify-content:start; gap:10px; text-align:left; font-size:12px; white-space:nowrap; }
.group span { flex:1; font-size:14px; font-weight:600; }
.group i { width:36px; height:36px; display:grid; place-items:center; border-radius:9px; flex:none; }
.group i.artist { border-radius:50%; }
small,p { display:block; color:var(--secondary); font-size:12px; font-weight:400; }
p { padding:10px; line-height:1.6; }
.music-playlist-list { min-height:0; }
.standalone { height:294px; }
@media (max-width:800px) { .music-workspace .music-playlist-header { min-height:38px; padding:2px 8px; } }
.expanded { width:100%; background:transparent; }
.music-banner { position:relative; isolation:isolate; overflow:hidden; border-radius:24px; background:linear-gradient(100deg,#081418dd 8%,#11192f66 65%,transparent),url('./assets/pulse.svg') center/cover; color:white; }
.music-banner .record { width:clamp(220px,32vw,480px); aspect-ratio:1; inset:-20% 7% auto auto; z-index:-1; transform:rotate(-26deg) scaleY(.84); }
.banner-text { padding:clamp(22px,2.45vw,38px) 4%; }
.banner-text h1 { font-size:clamp(32px,3.5vw,58px); margin:10px 0 0; max-width:62%; white-space:nowrap; text-overflow:ellipsis; overflow:hidden; letter-spacing:-.04em; line-height:1.23; font-weight:800; }
.banner-text p { padding:7px 0 0; color:#e4eafaaf; font-size:14px; max-width:64%; overflow:hidden; text-overflow:ellipsis; white-space:nowrap; }
.banner-actions { display:flex; gap:11px; margin-top:22px; }
.banner-actions button { border-radius:22px; padding:11px 20px; white-space:nowrap; }
.banner-actions button.primary { background:#45f7c7; color:#09241e; }
.banner-actions button:not(.primary) { background:#ffffff18; border:1px solid #ffffff36; color:white; }
.expanded nav { padding:20px 0 14px; gap:clamp(12px,2vw,30px); }
.expanded nav button { flex:none; font-size:15px; padding:10px 2px; position:relative; }
.expanded nav [aria-pressed=true] { background:none; color:var(--text); font-weight:700; }
.expanded nav [aria-pressed=true]:after { content:''; height:3px; border-radius:2px; position:absolute; inset:auto 0 -15px; background:var(--accent); }
.expanded .collection-search { margin-left:auto; width:min(32%,285px); }
.expanded .music-playlist-list { padding:10px 0; overflow:visible; }
.expanded .music-playlist-row { padding:3px 12px 3px 0; border-radius:12px; margin:0; }
.expanded .music-playlist-row>button:not(.music-playlist-select) { width:36px; height:36px; padding:6px; color:var(--secondary); }
.expanded .music-playlist-row>button:not(.music-playlist-select):hover { color:var(--accent); }
.expanded .music-playlist-select { gap:16px; padding:8px 6px; }
.expanded .music-playlist-index { background:none; border:0; font-size:13px; }
.expanded .music-playlist-copy strong { font-size:15px; }
.expanded .music-playlist-copy small { font-size:12px; }
.album-name { width:34%; font-size:13px; color:var(--secondary); text-overflow:ellipsis; overflow:hidden; white-space:nowrap; }
.expanded .group i,.sleeve { display:grid; place-items:center; position:relative; width:46px; height:46px; overflow:hidden; flex:none; border-radius:9px; color:white; background:radial-gradient(ellipse at 95% 20%,hsl(calc(var(--hue) + 54) 80% 70%),transparent 60%),linear-gradient(137deg,hsl(var(--hue) 50% 51%),hsl(var(--hue) 61% 14%)); }
.sleeve img { width:100%; height:100%; object-fit:cover; }
.sleeve .start { display:none; }
.music-playlist-select:hover .start { display:block; position:absolute; inset:0; background:#080913b3; width:100%; height:100%; padding:13px; }
.expanded .tools { justify-content:start; gap:12px; font-size:14px; }
.expanded .tools input { max-width:370px; padding:11px 14px; border-radius:24px; }
.expanded .tools button { border-radius:22px; padding:10px 17px; }
.expanded .groups { gap:20px; grid-template-columns:repeat(auto-fill,minmax(min(100%,152px),1fr)); margin-top:16px; }
.expanded .groups .group { display:grid; grid-template-columns:minmax(0,1fr) auto; padding:6px; gap:12px; color:var(--secondary); }
.expanded .groups span { color:var(--text); }
.expanded .group small { overflow:hidden; text-overflow:ellipsis; padding-top:4px; }
.expanded .groups i { grid-column:1/-1; width:100%; height:auto; aspect-ratio:1; border-radius:16px; }
.expanded .groups i.artist { border-radius:50%; }
.expanded .groups i svg { width:40%; height:40%; }
.expanded form { max-width:460px; padding:18px 0; gap:18px; }
@media (max-width:720px) {
  .expanded nav { flex-wrap:wrap; justify-content:space-between; gap:8px; }
  .expanded nav button { font-size:13px; }
  .expanded nav [aria-pressed=true] { color:var(--accent); }
  .expanded nav [aria-pressed=true]:after,.album-name,.expanded .music-playlist-index { display:none; }
  .expanded .collection-search { width:100%; }
  .music-banner .record { right:-16%; opacity:.62; top:4%; }
  .banner-text h1 { max-width:84%; }
  .banner-actions button { padding:9px 14px; }
  .expanded .music-playlist-select { gap:9px; }
  .expanded .music-playlist-row { padding:0; }
}
</style>
