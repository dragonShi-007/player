import { computed, onBeforeUnmount, provide, ref, watch } from 'vue'
import { lyricTime } from './learning/karaoke.js'

export const lyricClock = Symbol('lyricClock')

// Only the active lyric needs frame updates, not the player or the list.
export function provideLyricClock(current, playing, delay, lowPower = ref(false)) {
  const elapsed = ref(0)
  let frame, sampleAt
  function tick(now) {
    elapsed.value = now - sampleAt
    if (elapsed.value < 350) frame = requestAnimationFrame(tick)
  }
  watch([current, playing, lowPower], () => {
    cancelAnimationFrame(frame)
    elapsed.value = 0
    sampleAt = performance.now()
    if (playing.value && !lowPower.value) frame = requestAnimationFrame(tick)
  }, { immediate: true, flush: 'sync' })
  onBeforeUnmount(() => cancelAnimationFrame(frame))
  provide(lyricClock, computed(() => lyricTime(current.value, elapsed.value, playing.value, delay.value)))
}
