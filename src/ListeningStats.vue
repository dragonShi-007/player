<script setup>
import { computed, inject, ref, watch } from 'vue'
import { listening } from './useListening.js'
import { dateKey, rankings, listeningDuration as format } from './learning/listening.js'

const { years, enabled, clear } = inject(listening)
const today = ref(dateKey(new Date()))
const end = ref(today.value), category = ref('songs'), confirm = ref(false)
watch(years, () => {
  const now = dateKey(new Date())
  if (end.value === today.value) end.value = now
  today.value = now
})
const year = computed(() => end.value.slice(0,4))
const available = computed(() => [...new Set([year.value,today.value.slice(0,4), ...years.value.keys()])].sort().reverse())
const summary = computed(() => rankings(years.value.get(year.value)))
const days = computed(() => {
  const list = []
  const date = new Date(end.value+'T12:00:00')
  date.setDate(date.getDate()-6)
  for (let i=0;i<7;i++) {
    const key = dateKey(date)
    list.push({key, ms:years.value.get(key.slice(0,4))?.days.get(key) || 0})
    date.setDate(date.getDate()+1)
  }
  return list
})
const peak = computed(() => Math.max(1, ...days.value.map(d=>d.ms)))
function chooseYear(value) { end.value = value===today.value.slice(0,4) ? today.value : value+'-12-31' }
</script>

<template>
  <section class="listening">
    <header><strong>听歌统计</strong><label>本机记录 <input type="checkbox" role="switch" v-model="enabled"></label></header>
    <div class="week">
      <header><b>{{ format(days[6].ms) }}</b>
        <input type="date" :value="end" :max="today" aria-label="查看听歌日期" @change="e=>{if(e.target.value && e.target.validity.valid) end=e.target.value}" />
      </header>
      <small>{{ end===today ? '今天' : end }} · 含当天的近七日</small>
      <div class="bars">
        <button v-for="d in days" :key="d.key" :title="d.key+' · '+format(d.ms)" @click="end=d.key" :aria-pressed="end===d.key">
          <i :style="{height:Math.max(2,52*d.ms/peak)+'px'}" />{{ d.key.slice(5).replace('-','/') }}
        </button>
      </div>
    </div>
    <header><select aria-label="统计年份" :value="year" @change="chooseYear($event.target.value)">
      <option v-for="y in available" :value="y" :key="y">{{ y }} 年</option>
    </select><span>累计 {{ format(summary.total) }}</span></header>
    <div class="switch">
      <button v-for="(label,k) in {songs:'年度歌曲', artists:'歌手排行'}" :key="k" :aria-pressed="category===k" @click="category=k">{{ label }}</button>
    </div>
    <div v-for="(row,i) in summary[category].slice(0,50)" :key="i" class="rank">
      <em>{{ i+1 }}</em><div><strong>{{ row.title }}</strong><small v-if="row.artist">{{ row.artist }}</small></div><span>{{ format(row.ms) }}</span>
    </div>
    <p v-if="!summary.total">还没有听歌记录</p>
    <small>按实际播放时长排名，最多显示 50 名。仅保存在本机，不含视频和播放位置。</small>
    <div v-if="confirm" class="switch"><button @click="confirm=false">取消</button><button @click="clear(); end=today; confirm=false">确定清除所有年份</button></div>
    <button v-else class="clear" @click="confirm=true">清除听歌统计</button>
  </section>
</template>
<style scoped>
.listening { padding:6px; font-size:13px; }
header,.rank,.switch,.bars,label { display:flex; align-items:center; justify-content:space-between; gap:6px; }
.week { background:var(--tint); border-radius:14px; margin-block:14px; padding:12px; }
b { color:var(--accent); font-size:17px; }
small,.clear,label { color:var(--secondary); font-size:11px; }
input,select { font:inherit; color:inherit; background:var(--hover); border:0; border-radius:7px; padding:3px; accent-color:var(--accent); }
.bars { align-items:end; margin-top:14px; gap:2px; }
.bars button { display:grid; justify-items:center; padding:3px 0; font-size:10px; flex:1; }
i { background:var(--accent); width:66%; min-width:12px; border-radius:5px; opacity:.44; }
[aria-pressed=true] i { opacity:1; }
.switch { margin:12px 0; }
.switch button { flex:1; font-size:12px; }
.switch [aria-pressed=true] { color:var(--accent); background:var(--tint); }
.rank { padding:9px 0; border-top:1px solid var(--line); }
.rank div { flex:1; min-width:0; }
.rank strong,.rank small { display:block; text-overflow:ellipsis; overflow:hidden; white-space:nowrap; }
.rank span { font-size:11px; color:var(--secondary); }
em { color:var(--accent); font-weight:bold; width:22px; }
.clear { margin:8px auto; }
</style>
