<script setup>
import { onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { bandCount, ringLevels } from './learning/spectrum.js'

const props = defineProps({ levels: { type: Array, default: () => [] }, active: Boolean, measured: Boolean })
const canvas = ref(null)
const smoothed = new Float32Array(bandCount)
const ring = ringLevels(smoothed)
const spokes = Array.from(ring, (_, index) => {
  const turn = index / ring.length
  const angle = Math.PI + turn * 2 * Math.PI
  return { horizontal: Math.cos(angle), vertical: Math.sin(angle), color: `hsl(${turn * 360}, 85%, 58%)` }
})
let animation, observer, previous = 0

function step(seconds) {
  const rise = 1 - Math.exp(-seconds / 0.025)
  const fall = 1 - Math.exp(-seconds / 0.12)
  let moving = false
  for (let index = 0; index < bandCount; index += 1) {
    const target = props.active && props.measured ? props.levels[index] || 0 : 0
    const gap = target - smoothed[index]
    if (Math.abs(gap) < 0.002) smoothed[index] = target
    else {
      smoothed[index] += gap * (gap > 0 ? rise : fall)
      moving = true
    }
  }
  return moving
}

function draw() {
  const element = canvas.value
  if (!element?.width || !element.height) return
  const context = element.getContext('2d')
  const radius = element.width / 2
  const inner = radius * 0.797
  context.clearRect(0, 0, element.width, element.height)
  context.lineWidth = Math.max(1, radius * 0.009)
  context.lineCap = 'round'
  ringLevels(smoothed, ring)
  for (let index = 0; index < ring.length; index += 1) {
    const { horizontal, vertical, color } = spokes[index]
    const outer = inner + radius * (0.014 + ring[index] * 0.18)
    context.strokeStyle = color
    context.globalAlpha = 0.45 + ring[index] * 0.55
    context.beginPath()
    context.moveTo(radius + inner * horizontal, radius + inner * vertical)
    context.lineTo(radius + outer * horizontal, radius + outer * vertical)
    context.stroke()
  }
}

function resize() {
  const element = canvas.value
  const size = Math.round(element.clientWidth * Math.min(window.devicePixelRatio || 1, 2))
  element.width = element.height = size
  draw()
}

function animate(now) {
  const moving = step(Math.min(0.05, (now - previous) / 1000))
  previous = now
  draw()
  animation = moving ? requestAnimationFrame(animate) : undefined
}

function wake() {
  if (animation) return
  previous = performance.now()
  animation = requestAnimationFrame(animate)
}

watch(() => [props.active, props.measured, props.levels], wake)
onMounted(() => {
  observer = new ResizeObserver(resize)
  observer.observe(canvas.value)
  wake()
})
onBeforeUnmount(() => {
  cancelAnimationFrame(animation)
  observer?.disconnect()
})
</script>

<template>
  <canvas ref="canvas" class="music-visualizer" role="img" :aria-label="!active ? '音频频谱已暂停' : measured ? '实时环形音频频谱' : '正在分析音频频谱'" />
</template>
