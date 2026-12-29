<script setup>
import { computed, ref, watch } from 'vue'
import { isChinese } from './learning/corrections.js'
import { seconds, timestamp } from './learning/subtitle-file.js'
import { clock } from './learning/media-format.js'
import Icon from './Icon.vue'
const props = defineProps({ data: Object, index: Number, audio: Boolean, commit: Function, currentTime: Function })
const emit = defineEmits(['close', 'move'])
const row = computed(() => props.data.segments[props.index])
const chinese = computed(() => isChinese(row.value.unedited || row.value, props.data.language))
const text = ref(''), zh = ref(''), error = ref('')
const start = ref(''), end = ref('')
const display = value => timestamp(value).replace(',', '.').replace(/^00:/, '')
function parseTime(input, previous) {
  // Keep exact decoder precision when editing just the text.
  if (input === display(previous)) return previous
  const value = input.trim()
  return seconds(/[.,]/.test(value) ? value : value + '.000')
}
watch(row, value => {
  text.value = value.text
  zh.value = value.zh
  start.value = display(value.start)
  end.value = display(value.end)
  error.value = ''
}, { immediate: true })
function save(delta = 0, reset = false) {
  try {
    if (reset) props.commit(null)
    else if (text.value !== row.value.text || zh.value !== row.value.zh ||
        start.value !== display(row.value.start) || end.value !== display(row.value.end)) {
      props.commit({ text: text.value, zh: zh.value, start: parseTime(start.value, row.value.start),
        end: parseTime(end.value, row.value.end) })
    }
    if (delta) emit('move', props.index + delta)
    else emit('close')
  } catch (e) { error.value = e.message }
}
</script>
<template>
  <div class="dialog-title"><h2>编辑{{ audio ? '歌词' : '字幕' }} · {{ clock(row.start) }}</h2><button title="取消编辑" @click="emit('close')"><Icon name="close" /></button></div>
  <div class="step"><button :disabled="!index" @click="save(-1)">‹ 上一句</button>{{ index+1 }} / {{ data.segments.length }}<button :disabled="index === data.segments.length-1" @click="save(1)">下一句 ›</button></div>
  <div class="times">
    <div><label for="line-start">开始时间</label><button title="以当前播放位置作为开始时间" @click="start = display(currentTime())">取当前起点</button>
      <input id="line-start" v-model="start" maxlength="12" spellcheck="false" placeholder="00:00.000" /></div>
    <div><label for="line-end">结束时间</label><button title="以当前播放位置作为结束时间" @click="end = display(currentTime())">取当前终点</button>
      <input id="line-end" v-model="end" maxlength="12" spellcheck="false" placeholder="00:00.000" /></div>
  </div>
  <label>原文<textarea v-model="text" maxlength="6000" rows="3" autofocus /></label>
  <label v-if="!chinese">中文译文<textarea v-model="zh" maxlength="6000" rows="3" /></label>
  <p>切换句子时自动保存到本机。改动原文后，该句改用整句高亮。</p>
  <p v-if="error" role="alert">{{ error }}</p>
  <div class="step">
    <button :disabled="!row.unedited" @click="save(0,true)">恢复原句</button>
    <div class="spacer"></div><button @click="emit('close')">取消</button><button class="primary" @click="save()">保存修改</button>
  </div>
</template>
<style scoped>
.times { display:grid; grid-template-columns:repeat(2,minmax(0,1fr)); gap:14px; margin-top:10px; }
.times > div { display:flex; flex-wrap:wrap; align-items:center; justify-content:space-between; }
.times label { margin:0; font-size:13px; }
.times button { padding:6px 0; color:var(--accent); font-size:12px; }
.times input { min-width:0; width:100%; margin-top:3px; padding:8px 10px; color:var(--text); background:var(--hover); border:1px solid var(--line); border-radius:8px; font-variant-numeric:tabular-nums; }
[role=alert] { font-weight:600; color:var(--text); }
.step { display:flex; align-items:center; gap:6px; justify-content:space-between; font-size:13px; }
textarea { color:var(--text); background:var(--hover); border:1px solid var(--line); font:inherit; padding:10px; border-radius:8px; resize:vertical; line-height:1.55; }
p { font-size:12px; }
</style>
