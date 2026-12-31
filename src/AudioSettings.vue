<script setup>
import AudioOutput from './AudioOutput.vue'
import { computed, inject } from 'vue'
import { frequencies, playbackOptions, presets } from './learning/playback-options.js'
defineProps({ desktop: Boolean })
const { options } = inject(playbackOptions)
const name = computed(() => Object.keys(presets).find(key => presets[key].every((n,i) => options.bands[i] === n)) || '')
const label = hz => hz >= 1000 ? hz / 1000 + 'k' : hz
function choose(value) {
  if (presets[value]) options.bands = [...presets[value]]
}
</script>

<template>
  <label class="row">十段均衡器
    <select :value="name" aria-label="均衡器预设" @change="choose($event.target.value)">
      <option disabled value="">自定义</option>
      <option v-for="(_,key) in presets" :key="key">{{ key }}</option>
    </select>
  </label>
  <div class="eq">
    <label v-for="(hz,i) in frequencies" :key="hz">
      <output>{{ options.bands[i] > 0 ? '+' : '' }}{{ options.bands[i] }}</output>
      <span><input type="range" min="-12" max="12" step="1" v-model.number="options.bands[i]" :aria-label="hz + ' Hz'"
        :style="{ '--fill': (options.bands[i]+12)/24*100 + '%' }" @dblclick="options.bands[i] = 0" /></span>
      {{ label(hz) }}
    </label>
  </div>
  <small>频率单位 Hz · 增益 ±12 dB · 双击滑块归零</small>
  <template v-if="desktop">
    <AudioOutput />
    <label class="row">
      <span>自动音量均衡<small>只调整播放增益，保留原始音乐文件。</small></span>
      <input type="checkbox" role="switch" v-model="options.normalize" />
    </label>
    <label v-if="options.normalize" class="row">响度分析
      <select v-model="options.fullGain">
        <option :value="false">快速 · 前 60 秒</option><option :value="true">全曲 · −16 LUFS</option>
      </select>
    </label>
    <label class="row">歌曲衔接
      <select v-model="options.transition">
        <option value="off">正常切换</option><option value="gapless">无缝衔接</option><option value="fade">交叉淡化</option>
      </select>
    </label>
    <label v-if="options.transition === 'fade'" class="row">淡化时长
      <input type="range" min="1" max="8" v-model.number="options.seconds" :style="{ '--fill': (options.seconds-1)/7*100 + '%' }" />{{ options.seconds }} 秒
    </label>
    <small>下次打开歌曲时生效。无缝衔接适用于系统默认输出、关闭音量均衡的顺序与循环播放。其他设置可能有短暂间隔。</small>
  </template>
</template>
<style scoped>
.eq { display:grid; grid-template-columns:repeat(10,1fr); gap:2px; padding:12px 4px; border-radius:12px; background:var(--hover); }
.eq label { min-width:0; margin:0; gap:6px; justify-items:center; font-size:11px; color:var(--secondary); }
output { font-weight:650; font-variant-numeric:tabular-nums; color:var(--accent); }
.eq span { display:grid; width:22px; height:115px; place-items:center; position:relative; }
.eq input { position:absolute; width:112px; transform:rotate(-90deg); }
</style>
