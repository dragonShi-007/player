<script setup>
import { onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { visualizers } from './learning/music-player.js'
import { bandCount, ringLevels } from './learning/spectrum.js'

const props = defineProps({ effect: String, theme: String, hue: Number, levels: { type: Array, default: () => [] }, active: Boolean, measured: Boolean })
const canvas = ref(null)
const smoothed = new Float32Array(bandCount)
const ring = ringLevels(smoothed)
const samples = new Float32Array(100)
const spokes = Array.from(ring, (_, index) => {
  const turn = index / ring.length
  const angle = Math.PI + turn * 2 * Math.PI
  return { horizontal: Math.cos(angle), vertical: Math.sin(angle), color: `hsl(${turn * 360}, 85%, 58%)` }
})
let animation, observer, previous = 0

function step(seconds) {
  if (props.effect === 'wave') {
    for (let i = 0; i < samples.length; i++) samples[i] = props.active && props.measured ? props.levels[i] || 0 : 0
    return false
  }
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

function drawStrip(context, width, height) {
  context.lineCap = 'round'
  const colors = context.createLinearGradient(0, 0, width, 0)
  const style = getComputedStyle(canvas.value)
  colors.addColorStop(0, style.getPropertyValue('--sung-color'))
  colors.addColorStop(1, style.getPropertyValue('--spark'))
  context.strokeStyle = colors
  context.beginPath()
  if (props.effect === 'wave') {
    context.lineWidth = Math.max(1, height * .05)
    samples.forEach((value, i) => {
      const x = width * i / (samples.length - 1)
      context.lineTo(x, height * (.5 - Math.tanh(value * 2) * .46))
    })
  } else {
    const stride = width / bandCount
    context.lineWidth = stride * .53
    smoothed.forEach((level, i) => {
      const x = (i + .5) * stride
      const amplitude = .5 + level * height * .41
      context.moveTo(x, height / 2 - amplitude)
      context.lineTo(x, height / 2 + amplitude)
    })
  }
  context.stroke()
}

function draw() {
  const element = canvas.value
  if (!element?.width || !element.height) return
  const context = element.getContext('2d')
  const radius = element.width / 2
  const inner = radius * 0.797
  context.clearRect(0, 0, element.width, element.height)
  if (props.effect !== 'ring') return drawStrip(context, element.width, element.height)
  const tint = getComputedStyle(element).getPropertyValue('--sung-color')
  context.lineWidth = Math.max(1, radius * 0.009)
  context.lineCap = 'round'
  ringLevels(smoothed, ring)
  for (let index = 0; index < ring.length; index += 1) {
    const { horizontal, vertical, color } = spokes[index]
    const outer = inner + radius * (0.014 + ring[index] * 0.18)
    context.strokeStyle = props.theme === 'neon' ? color : tint
    context.globalAlpha = 0.45 + ring[index] * 0.55
    context.beginPath()
    context.moveTo(radius + inner * horizontal, radius + inner * vertical)
    context.lineTo(radius + outer * horizontal, radius + outer * vertical)
    context.stroke()
  }
}

let resizeTimer
function resize() {
  const element = canvas.value
  const ratio = Math.min(window.devicePixelRatio || 1, 2)
  const width = Math.round(element.clientWidth * ratio)
  const height = Math.round(element.clientHeight * ratio)
  if (width === element.width && height === element.height) return
  element.width = width
  element.height = height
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

watch(() => [props.active, props.measured, props.levels, props.theme, props.hue], wake)
onMounted(() => {
  resize()
  observer = new ResizeObserver(() => {
    clearTimeout(resizeTimer)
    resizeTimer = setTimeout(resize,120)
  })
  observer.observe(canvas.value)
  wake()
})
onBeforeUnmount(() => {
  cancelAnimationFrame(animation)
  clearTimeout(resizeTimer)
  observer?.disconnect()
})
</script>

<template>
  <canvas ref="canvas" class="music-visualizer" :class="{ strip: effect !== 'ring' }" role="img" :aria-label="!active ? '音频频谱已暂停' : measured ? visualizers[effect] : '正在分析音频频谱'" />
</template>
