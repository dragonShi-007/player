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
