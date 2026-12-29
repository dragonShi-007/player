<script setup>
import { computed, ref, watch } from 'vue'
import { isChinese } from './learning/corrections.js'
import { clock } from './learning/media-format.js'
import Icon from './Icon.vue'
const props = defineProps({ data: Object, index: Number, audio: Boolean, commit: Function })
const emit = defineEmits(['close', 'move'])
const row = computed(() => props.data.segments[props.index])
const chinese = computed(() => isChinese(row.value.unedited || row.value, props.data.language))
const text = ref(''), zh = ref(''), error = ref('')
watch(row, value => { text.value = value.text; zh.value = value.zh; error.value = '' }, { immediate: true })
function save(delta = 0, reset = false) {
  try {
    if (reset || text.value !== row.value.text || zh.value !== row.value.zh) {
      props.commit(reset ? null : { text: text.value, zh: zh.value })
    }
    if (delta) emit('move', props.index + delta)
    else emit('close')
  } catch (e) { error.value = e.message }
}
</script>
<template>
  <div class="dialog-title"><h2>编辑{{ audio ? '歌词' : '字幕' }} · {{ clock(row.start) }}</h2><button title="取消编辑" @click="emit('close')"><Icon name="close" /></button></div>
  <div class="step"><button :disabled="!index" @click="save(-1)">‹ 上一句</button>{{ index+1 }} / {{ data.segments.length }}<button :disabled="index === data.segments.length-1" @click="save(1)">下一句 ›</button></div>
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
.step { display:flex; align-items:center; gap:6px; justify-content:space-between; font-size:13px; }
textarea { color:var(--text); background:var(--hover); border:1px solid var(--line); font:inherit; padding:10px; border-radius:8px; resize:vertical; line-height:1.55; }
p { font-size:12px; }
</style>
