export const neutral = { brightness:100, contrast:100, saturation:100, sharpness:0 }
export function pictureFilter(values, id) {
  if (Object.keys(neutral).every(k => values[k] === neutral[k])) return 'none'
  const { brightness, contrast, saturation, sharpness } = values
  return `brightness(${brightness}%) contrast(${contrast}%) saturate(${saturation}%)` +
    (sharpness ? ' url(#' + id + ')' : '')
}
export function chapterList(rows, duration) {
  return (rows || []).filter(c => Number.isFinite(c.start) && c.start >= 0 && c.start < duration)
    .map((c,i) => ({ start:c.start, title:c.title?.trim() || '章节 ' + (i+1) }))
}
export function frameRate(info) {
  const [num, den = 1] = String(info?.frameRate).split('/').map(Number)
  const fps = num / den
  return Number.isFinite(fps) && fps > 0 ? fps.toFixed(2) + ' fps' : ''
}
export function sourceStats(info) {
  const rate = Number(info?.bitRate)
  return [info?.codec?.toUpperCase(), frameRate(info),
    Number.isFinite(rate) && rate > 0 && (rate / 1e6).toFixed(2) + ' Mbps'].filter(Boolean).join(' · ')
}

// Report displayed frames per wall second, independently of the encoded frame rate.
export function playbackSample(el, now, previous) {
  const data = el.getVideoPlaybackQuality?.()
  const dropped = data?.droppedVideoFrames ?? el.webkitDroppedFrameCount
  const total = data?.totalVideoFrames ?? el.webkitDecodedFrameCount
  const bytes = el.webkitVideoDecodedByteCount
  const sample = { total, dropped, bytes, now, time:el.currentTime, paused:el.paused || el.seeking }
  if (!previous || sample.paused || previous.paused) return sample
  const seconds = (now - previous.now) / 1000
  const delta = sample.time - previous.time
  if (seconds <= 0 || seconds > 4 || delta < 0 || delta > seconds * el.playbackRate + .5) return sample
  const frames = total - previous.total - (dropped - previous.dropped)
  if (frames >= 0) sample.fps = frames / seconds
  if (delta > .2 && bytes > previous.bytes) sample.bps = (bytes - previous.bytes) * 8 / delta
  return sample
}

export function safeCaptionBox(screen, header, controls, offset, height) {
  const top = Math.max(0, (header?.bottom ?? screen.top) - screen.top)
  const bottom = Math.max(0, screen.bottom - (controls?.top ?? screen.bottom))
  const gap = Math.min(10, screen.height * .04)
  const space = Math.max(0, screen.height - top - bottom - 2 * gap)
  // Move a tall bilingual block down before shrinking text.
  const inset = Math.min(Math.max(0, screen.height * offset / 100 - bottom - gap), Math.max(0, space - height))
  return { bottom:bottom + gap + inset + 'px', transform:'scale(' + Math.min(1, space / Math.max(1,height)) + ')' }
}
