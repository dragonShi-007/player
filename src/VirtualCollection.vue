<script setup>
import { computed, onBeforeUnmount, onMounted, ref, shallowRef, watch } from 'vue'
import { virtualRange } from './learning/virtual-range.js'

const props = defineProps({ items:{type:Array,required:true}, grid:Boolean })
const host = ref(null)
const range = shallowRef({start:0,end:20,top:0,bottom:0})
const visible = computed(() => props.items.slice(range.value.start,range.value.end))
let viewport, observer, frame, first
function measure() {
  frame = 0
  const root = host.value
  if (!root || !viewport.clientHeight) return
  if (!root.firstElementChild) {
    if (props.items.length) range.value = {start:0,end:20,top:0,bottom:0}
    return
  }
  if (first !== root.firstElementChild) {
    if (first) observer.unobserve(first)
    first = root.firstElementChild
    observer.observe(first)
  }
  const style = getComputedStyle(root)
  const columns = props.grid ? style.gridTemplateColumns.split(' ').length : 1
  const pitch = first.getBoundingClientRect().height + (parseFloat(style.rowGap) || 0)
  if (!pitch) return
  const offset = viewport.getBoundingClientRect().top - root.getBoundingClientRect().top
  const next = virtualRange(props.items.length,columns,pitch,offset,viewport.clientHeight,props.grid ? 2 : 5)
  if (Object.keys(next).some(key => range.value[key] !== next[key])) range.value = next
}
function schedule() {
  if (!frame) frame = requestAnimationFrame(measure)
}
watch([() => props.items, () => props.items.length],schedule,{flush:'post'})
onMounted(() => {
  viewport = host.value.closest('.music-playlist:not(.expanded) .music-playlist-list, .hub-body')
  observer = new ResizeObserver(schedule)
  observer.observe(viewport)
  observer.observe(host.value)
  viewport.addEventListener('scroll',schedule,{passive:true})
  measure()
})
onBeforeUnmount(() => {
  viewport?.removeEventListener('scroll',schedule)
  observer?.disconnect()
  cancelAnimationFrame(frame)
})
</script>

<template>
  <div ref="host" class="virtual-collection" :style="{paddingTop:range.top+'px',paddingBottom:range.bottom+'px'}">
    <slot :items="visible" :start="range.start" />
  </div>
</template>

<style scoped>
.virtual-collection { display:grid; overflow-anchor:none; }
.virtual-collection:not(.videos) { grid-template-columns:minmax(0,1fr); }
</style>
