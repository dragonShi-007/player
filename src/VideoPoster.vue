<script setup>
import { inject, onMounted, onBeforeUnmount, ref, watch } from 'vue'
import { posterKey } from './learning/video-posters.js'
import Icon from './Icon.vue'

const props = defineProps({ item:{ type:Object, required:true } })
const queue = inject(posterKey)
const host = ref(null), url = ref(''), visible = ref(false)
let observer
onMounted(() => {
  if (!window.IntersectionObserver) { visible.value = true; return }
  observer = new IntersectionObserver(([entry]) => { visible.value = entry.isIntersecting }, { rootMargin:'120px' })
  observer.observe(host.value)
})
onBeforeUnmount(() => observer?.disconnect())
watch([visible, () => props.item.id, () => props.item.positionKey], ([inView], _, cleanup) => {
  url.value = ''
  if (inView) cleanup(queue.request(props.item, source => { url.value = source }))
})
</script>
<template>
  <span ref="host" class="video-poster" aria-hidden="true">
    <img v-if="url" :src="url" alt="" decoding="async" @error="url=''" />
    <Icon v-else name="film" :size="32"/>
  </span>
</template>
<style scoped>
.video-poster { display:grid; place-items:center; background:linear-gradient(116deg,#141c2c66,#093b4c66),url('./assets/stars.webp') center/cover; color:#ffffffbd; overflow:hidden; }
.video-poster img { display:block; width:100%; height:100%; object-fit:cover; min-height:0; min-width:0; }
</style>
