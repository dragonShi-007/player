<script setup>
import { computed, inject, ref, watch } from 'vue'
import ListeningStats from './ListeningStats.vue'
import Icon from './Icon.vue'
import { collection } from './useCollection.js'
import { trackKey } from './learning/music-collection.js'

const props = defineProps({
  tracks: { type: Array, default: () => [] }, currentPath: String, busy: Boolean, standalone: Boolean,
  closeLabel: { type: String, default: '收起歌单' }
})
const emit = defineEmits(['select', 'import', 'remove', 'close'])
const { lists, view, selected, group, groups, scanning, change } = inject(collection)
const stats = ref(false)
const views = { all: '全部', lists: '歌单', album: '专辑', artist: '歌手' }
const query = ref(''), action = ref(''), title = ref(''), error = ref(''), adding = ref('')
const custom = computed(() => group.value && view.value === 'lists')
const match = text => text.toLocaleLowerCase().includes(query.value.trim().toLocaleLowerCase())
const shown = computed(() => (group.value?.tracks ?? props.tracks)
  .filter(t => match([t.title, t.artist, t.album, t.name].join(' '))))
watch([view, selected], () => { query.value = action.value = adding.value = error.value = '' })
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
  <aside class="sidebar music-playlist" :class="{ standalone }" aria-label="本地音乐歌单">
    <div class="panel-tools music-playlist-header">
      <strong><Icon name="list" /> 我的歌单 <span>{{ tracks.length }}</span></strong>
      <div class="spacer" />
      <button :disabled="busy" title="添加本地音乐" aria-label="导入音乐" @click="emit('import')"><Icon name="import" :size="16" /><span>导入音乐</span></button>
      <button type="button" :title="closeLabel" :aria-label="closeLabel" @click="emit('close')"><Icon name="close" /></button>
    </div>
    <nav aria-label="音乐分类">
      <button v-for="(label,key) in views" :key="key" :aria-pressed="!stats && view === key" @click="stats=false; view = key; selected = ''; adding = ''; form('')">{{ label }}</button>
      <button :aria-pressed="stats" title="听歌统计" @click="stats=true">统计</button>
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
            <i :class="view"><Icon :name="view === 'lists' ? 'list' : view === 'artist' ? 'artist' : 'disc'" /></i>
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
        <input v-if="tracks.length > 10" v-model="query" type="search" aria-label="搜索歌曲" placeholder="歌曲、歌手或专辑" />
        <div v-for="(track,index) in shown" :key="trackKey(track)" class="music-playlist-row" :class="{active: trackKey(track) === currentPath}">
          <button class="music-playlist-select" :disabled="busy" :title="'播放 ' + track.title" @click="emit('select', track)">
            <span class="music-playlist-index"><Icon v-if="trackKey(track) === currentPath" name="volume" :size="15" /><span v-else>{{ String(index+1).padStart(2,'0') }}</span></span>
            <span class="music-playlist-copy"><strong>{{ track.title }}</strong><small>{{ track.linked ? '引用 · ' : '' }}{{ [track.artist,track.album].filter(Boolean).join(' · ') || track.name }}</small></span>
          </button>
          <template v-if="custom">
            <button title="上移" :disabled="index === 0 || !!query" @click="update(selected, 'up', trackKey(track))">↑</button>
            <button title="下移" :disabled="index === shown.length - 1 || !!query" @click="update(selected, 'down', trackKey(track))">↓</button>
            <button title="仅从此歌单移除" @click="update(selected, 'remove', trackKey(track))"><Icon name="close" :size="15" /></button>
          </template>
          <template v-else>
            <button title="添加到歌单" :aria-label="'添加到歌单 ' + track.title" @click="adding = trackKey(track)">＋</button>
            <button v-if="view === 'all'" class="music-playlist-remove" :disabled="busy" :title="'移出歌单 ' + track.title" @click="emit('remove', track)"><Icon name="trash" :size="15" /></button>
          </template>
        </div>
        <div v-if="!tracks.length" class="music-playlist-empty"><strong>歌单还是空的</strong><button class="primary" :disabled="busy" @click="emit('import')">导入音乐</button></div>
        <p v-else-if="!shown.length">{{ custom && !query ? '从全部歌曲旁点 ＋ 添加，离线歌曲会暂时隐藏。' : '没有匹配的歌曲' }}</p>
      </template>
      <p v-if="error" role="alert">{{ error }}</p>
    </div>
  </aside>
</template>

<style scoped>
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
</style>
