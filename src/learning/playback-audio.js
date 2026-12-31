// Require sustained playback and a real audio stream in the source. Never use
// sound levels: an intentionally quiet scene can have perfectly valid audio.
export function createAudioMonitor() {
  let since = null
  function reset() { since = null }
  function missing(video, track) {
    const time = video.currentTime
    const decoded = video.webkitAudioDecodedByteCount
    const missingTrack = video.audioTracks
      ? video.audioTracks.length === 0 && !(decoded > 0)
      : decoded === 0
    if (!track || !missingTrack || !video.videoWidth || video.readyState < 2 ||
        video.muted || video.volume === 0 || video.paused || video.seeking || video.ended ||
        !Number.isFinite(time) || time < (track.startSeconds || 0)) {
      reset()
      return false
    }
    if (since === null || time < since) since = time
    return time - since >= 3
  }
  return { reset, missing }
}

// Some WebViews delegate volume to the device. Metadata loading, autoplay
// and seeking must continue even when the volume setter is unavailable.
export function applyMediaVolume(element, value) {
  if (!element) return false
  try {
    if (element.volume !== value) element.volume = value
    return Math.abs(element.volume - value) < .001
  } catch { return false }
}

// libmpv receives the saved volume in open_local_audio. Check it only after
// the output is live, and never let a delayed restore override a user change.
export function nativeVolume(write, rejected, initial) {
  let attempts = 0, confirmed = initial, pending, writing = false, stopped = false
  async function submit(value, manual) {
    pending = { value, manual }
    if (writing) return
    writing = true
    try {
      while (pending && !stopped) {
        const next = pending
        pending = null
        try {
          await write(next.value)
          confirmed = next.value
          attempts = 3
        } catch (error) {
          if (!stopped && !pending && next.manual) rejected(confirmed, error)
        }
      }
    } finally { writing = false }
  }
  return {
    restore(status, desired) {
      if (stopped || writing || attempts >= 3 || status.state !== 3 ||
          !Number.isFinite(status.volume) || status.volume < 0) return
      confirmed = Math.min(100, status.volume)
      if (status.volume === desired) { attempts = 3; return }
      attempts++
      return submit(desired, false)
    },
    change(value) {
      attempts = 3
      return submit(value, true)
    },
    stop() { stopped = true; pending = null }
  }
}
