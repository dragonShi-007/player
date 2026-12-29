import { onBeforeUnmount, provide, reactive, ref, watch } from 'vue'
import { playbackOptions, playbackPreferences } from './learning/playback-options.js'
import { readPreference, savePreference } from './learning/lyric-window.js'

export function providePlaybackOptions(onSleep) {
  const options = reactive(playbackPreferences(readPreference('playback-options')))
  watch(options, value => savePreference('playback-options', value))
  const sleep = ref(0), minutesLeft = ref(0)
  let timer
  watch(sleep, minutes => {
    clearInterval(timer)
    minutesLeft.value = minutes
    if (!minutes) return
    const until = Date.now() + minutes * 60000
    timer = setInterval(() => {
      minutesLeft.value = Math.ceil((until - Date.now()) / 60000)
      if (minutesLeft.value <= 0) { sleep.value = 0; onSleep() }
    }, 1000)
  })
  onBeforeUnmount(() => clearInterval(timer))
  provide(playbackOptions, { options, sleep, minutesLeft })
  return options
}
