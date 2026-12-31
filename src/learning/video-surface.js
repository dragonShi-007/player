// Only geometry crosses IPC. The browser keeps the transparent click target,
// captions and controls above the platform view.
export function videoViewport(rect, scale, hidden) {
  if (hidden || !rect.width || !rect.height) return {visible:false,x:0,y:0,width:0,height:0}
  const pixel = n => Math.max(0,Math.round(n * scale))
  const x = pixel(rect.left), y = pixel(rect.top)
  return { visible:true,x,y,width:Math.max(1,pixel(rect.right)-x),height:Math.max(1,pixel(rect.bottom)-y) }
}

let owner
export function connectSurface(canvas, send, fail) {
  const doc = canvas.ownerDocument, win = doc.defaultView
  const box = canvas.parentElement, shell = box.closest('.shell')
  const hub = box.closest('.hub-inner')
  let closed = false, frame, previous, busy = false, dirty = false
  function cover() {
    if (owner !== canvas) return
    owner = null
    doc.documentElement.removeAttribute('data-video-surface')
    for (const side of ['top','left','right','bottom']) shell.style.removeProperty('--video-'+side)
  }
  function expose(rect) {
    owner = canvas
    doc.documentElement.setAttribute('data-video-surface','')
    for (const side of ['top','left','right','bottom']) {
      shell.style.setProperty('--video-'+side,rect[side]+'px')
    }
  }
  async function update() {
    frame = 0
    if (closed) return
    if (busy) { dirty = true; return }
    const rect = box.getBoundingClientRect()
    const area = videoViewport(rect,win.devicePixelRatio || 1,doc.hidden)
    const key = JSON.stringify(area)
    if (previous === key) return
    previous = key
    if (!area.visible) cover()
    busy = true
    try {
      await send('viewport',area)
      if (!closed && area.visible && !doc.hidden && box.getClientRects().length) expose(rect)
    } catch (error) {
      if (!closed) fail(error)
    } finally {
      busy = false
      if (dirty) { dirty = false; schedule() }
    }
  }
  function schedule() {
    if (!closed && !frame) frame = win.requestAnimationFrame(update)
  }
  function visibility() {
    if (doc.hidden) { cover(); void update() }
    else { previous = null; schedule() }
  }
  const observer = new ResizeObserver(schedule)
  observer.observe(box)
  win.addEventListener('resize',schedule)
  doc.addEventListener('visibilitychange',visibility)
  doc.addEventListener('scroll',schedule,true)
  hub?.addEventListener('animationend',schedule)
  schedule()
  return {
    schedule,
    close() {
      closed = true
      cover()
      observer.disconnect()
      win.cancelAnimationFrame(frame)
      win.removeEventListener('resize',schedule)
      doc.removeEventListener('visibilitychange',visibility)
      doc.removeEventListener('scroll',schedule,true)
      hub?.removeEventListener('animationend',schedule)
    }
  }
}
