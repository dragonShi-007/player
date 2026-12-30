<script setup>
import { computed } from 'vue'
import Icon from './Icon.vue'
import languages from './learning/lyrics-languages.json'

const props = defineProps({ options: Object, removing: Boolean })
defineEmits(['install', 'remove', 'mlx', 'lyrics'])
const model = defineModel('model')
const recognizer = defineModel('recognizer')
const source = defineModel('source')
const language = defineModel('language')
const cpuOnly = defineModel('cpuOnly')
const names = { whisper: 'Whisper Large V3 Turbo', gemma: 'Gemma 3 12B Q5_K_M', vocals: 'UVR MDX Voc_FT' }
const roles = { whisper: '语音识别', gemma: '翻译与解析', vocals: '人声分离' }
const system = computed(() => props.options.performance)
const usage = computed(() => props.options.lastUsage)
const weights = computed(() => props.options.inventory || [])
const total = computed(() => weights.value.reduce((n, item) => n + item.bytes, 0))
function size(bytes) {
  if (bytes == null) return '大小未知'
  if (!bytes) return '0 MB'
  return bytes >= 1e9 ? (bytes / 1e9).toFixed(2) + ' GB' : (bytes / 1e6).toFixed(1) + ' MB'
}
</script>

<template>
  <section class="manager">
    <div class="overview">
      <div>内置权重占用<strong>{{ size(total) }}</strong></div>
      <div v-if="system">系统可用内存<strong>{{ system.availableGiB }} / {{ system.totalGiB }} GiB</strong></div>
      <div>上次推理进程峰值<strong>{{ usage?.peakBytes ? size(usage.peakBytes) : '暂无记录' }}</strong></div>
    </div>
    <p v-if="usage">上次任务使用 {{ [usage.vocals && usage.vocals + ' 分离人声', usage.speech && usage.speech + ' 识别', usage.translation && usage.translation + ' 翻译或解析'].filter(Boolean).join('、') }}。峰值含音频处理，不含本机 Ollama 进程。</p>
    <p v-else>任务结束时释放内置模型，运行后可在这里查看推理设备和内存峰值。</p>
    <p v-if="usage?.elapsedMs">上次耗时 {{ (usage.elapsedMs / 1000).toFixed(1) }} 秒
      <template v-if="usage.firstSentenceMs != null"> · 首句 {{ (usage.firstSentenceMs / 1000).toFixed(1) }} 秒</template>
      <template v-if="usage.overlap"> · 识别与翻译并行</template>
    </p>
    <fieldset :disabled="removing">
      <label v-if="options.installed">默认语音识别
        <select v-model="recognizer">
          <option value="auto">自动选择{{ options.mlxModel && !cpuOnly ? ' · 优先 MLX' : '' }}</option>
          <option v-if="weights.some(w => w.id === 'whisper' && w.ready)" value="whisper">内置 · Whisper Large V3 Turbo</option>
          <option v-if="options.manual" value="manual">本机 · faster-whisper（{{ size(options.manualBytes) }}）</option>
        </select>
      </label>
      <label v-if="options.models.length">默认翻译与解析
        <select v-model="model">
          <option v-for="name in options.models" :key="name" :value="name">{{ name === 'local:gemma-3-12b' ? names.gemma : 'Ollama · ' + name + '（' + size(options.ollama?.find(o => o.name === name)?.bytes) + '）' }}</option>
        </select>
      </label>
      <label v-if="system?.windows || system?.appleSilicon" class="cpu"><input v-model="cpuOnly" type="checkbox" />{{ system.appleSilicon ? '识别和分离人声仅用 CPU' : '语音识别仅用 CPU' }}</label>
      <div class="heading">
        <h3>内置模型</h3>
        <select v-if="options.engine" v-model="source" aria-label="下载来源">
          <option value="auto">自动选择来源</option><option value="china">国内镜像</option><option value="official">官方源</option>
        </select>
      </div>
      <div class="weight" v-for="item in weights" :key="item.id">
        <div>
          <strong>{{ names[item.id] }}</strong>
          <small>{{ roles[item.id] }} · {{ item.ready ? '已就绪' : item.bytes ? '待校验' : '未安装' }} · {{ size(item.bytes || item.expected) }}</small>
        </div>
        <div class="tools">
          <button v-if="options.engine" @click="$emit('install', item.id === 'vocals' ? 'vocals' : source, item.id === 'vocals' ? null : item.id)">{{ item.bytes ? '校验修复' : '安装' }}</button>
          <button v-if="options.engine && !item.ready" @click="$emit('install', item.id === 'vocals' ? 'vocals-offline' : 'offline', item.id === 'vocals' ? null : item.id)">离线导入</button>
          <button v-if="item.bytes" :title="'删除 ' + names[item.id]" @click="$emit('remove', item.id, names[item.id])"><Icon name="trash" :size="16" />删除</button>
        </div>
      </div>
      <p v-if="!options.engine">精简版请先到「设置 → 更新与诊断」安装配套引擎。</p>
      <h3>其他本地模型</h3>
      <p>解绑只会移除播放器的关联。Ollama 模型由本机 Ollama 管理。</p>
      <div v-if="system?.appleSilicon" class="weight">
        <div><strong>MLX Whisper</strong><small>{{ options.mlxModel ? options.mlxModel + ' · ' + size(options.mlxBytes) : '需使用支持 MLX 的引擎' }}</small></div>
        <div class="tools">
          <button @click="$emit('mlx', true)">选择目录</button>
          <button v-if="options.mlxModel" @click="$emit('mlx', false)">解绑</button>
        </div>
      </div>
      <div class="weight">
        <div><strong>歌词专用识别模型</strong>
          <small v-if="options.lyricsModel">{{ options.lyricsModel.name }} · {{ languages[options.lyricsModel.language] }} · {{ options.lyricsModel.available ? size(options.lyricsModel.bytes) : '目录不可用' }}</small>
          <small v-else>为指定语言选择 faster-whisper 目录</small>
        </div>
        <div class="tools">
          <select v-model="language" aria-label="歌词专用模型语言"><option v-for="(name, code) in languages" :key="code" :value="code">{{ name }}</option></select>
          <button @click="$emit('lyrics', language)">选择目录</button>
          <button v-if="options.lyricsModel" @click="$emit('lyrics', null)">解绑</button>
        </div>
      </div>
    </fieldset>
  </section>
</template>

<style scoped>
fieldset { padding: 0; margin: 0; border: 0; min-width: 0; }
.overview { display: grid; grid-template-columns: repeat(3, 1fr); gap: 1px; border-radius: 12px; background: var(--tint); padding: 14px 0; }
.overview div { text-align: center; font-size: 12px; color: var(--secondary); }
.overview div + div { border-left: 1px solid var(--line); }
.overview strong { display: block; margin-top: 6px; color: var(--text); font-weight: 550; font-size: 16px; }
p, small { color: var(--secondary); font-size: 12px; line-height: 1.65; }
p { margin: 8px 0; }
small { display: block; margin-top: 4px; }
h3 { margin: 18px 0 6px; font-size: 14px; }
.heading, .weight, .tools, .cpu { display: flex; align-items: center; gap: 6px; }
.heading, .weight { justify-content: space-between; flex-wrap: wrap; }
.weight { padding: 12px 0; border-top: 1px solid var(--line); overflow-wrap: anywhere; }
.tools button, .tools select, .heading select { font-size: 12px; padding: 7px 9px; width: auto; background: var(--tint); }
.tools button:hover { background: var(--hover); }
.heading h3 { margin: 12px 0; }
</style>
