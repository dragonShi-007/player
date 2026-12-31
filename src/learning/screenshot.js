import { invoke } from '@tauri-apps/api/core'

async function captioned(frame, lines) {
  const img = new Image()
  const url = URL.createObjectURL(new Blob([frame], { type:'image/png' }))
  try {
    img.src = url
    await img.decode()
    const canvas = document.createElement('canvas')
    const w = canvas.width = img.naturalWidth
    const h = canvas.height = img.naturalHeight
    const ctx = canvas.getContext('2d')
    ctx.drawImage(img, 0, 0)
    const size = Math.min(w / 21, h / 24)
    ctx.textAlign = 'center'
    ctx.font = '600 ' + size + 'px sans-serif'
    ctx.lineJoin = 'round'
    ctx.lineWidth = Math.max(1, size * .13)
    ctx.strokeStyle = 'rgba(0,0,0,.88)'
    ctx.fillStyle = '#fff'
    lines.forEach((line, i) => {
      const y = h * .93 - (lines.length - 1 - i) * size * 1.28
      ctx.strokeText(line, w / 2, y, w * .92)
      ctx.fillText(line, w / 2, y, w * .92)
    })
    const blob = await new Promise(resolve => canvas.toBlob(resolve, 'image/png'))
    if (!blob) throw Error('截图尺寸超过系统画布限制')
    return blob.arrayBuffer()
  } finally { URL.revokeObjectURL(url) }
}

export async function screenshot(sourceUrl, at, lines) {
  const data = await invoke('video_frame', {sourceUrl, at})
  const frame = lines.length ? await captioned(data, lines) : data
  return invoke('save_video_frame', new Uint8Array(frame))
}
