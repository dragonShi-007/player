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
export function sourceStats(info) {
  const [num, den = 1] = String(info?.frameRate).split('/').map(Number)
  const fps = num / den
  const rate = Number(info?.bitRate)
  return [info?.codec?.toUpperCase(), Number.isFinite(fps) && fps > 0 && fps.toFixed(2) + ' fps',
    Number.isFinite(rate) && rate > 0 && (rate / 1e6).toFixed(2) + ' Mbps'].filter(Boolean).join(' · ')
}
