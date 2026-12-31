import { invoke } from '@tauri-apps/api/core'
import { connectSurface } from './video-surface.js'
import { readPreference } from './lyric-window.js'

export const preferNativeOutput = () => readPreference('playback-options')?.nativeOutput !== false

export function enginePreference() {
  const mode = readPreference('playback-options')?.videoEngine
  return mode === 'system' ? 'system' : 'mpv'
}

// Match the physical viewport and preserve aspect ratio. Keep one bounded
// transfer in flight, even on very large or high-DPI monitors.
export function frameSize(width, height, boxWidth, boxHeight, dpr = 1) {
  const scale = Math.min(1, 4096 / Math.max(width,height), Math.sqrt(8847360 / (width * height)),
    ((boxWidth || 960) * dpr) / width, ((boxHeight || 540) * dpr) / height)
  return { width: Math.max(1, Math.floor(width * scale)), height: Math.max(1, Math.floor(height * scale)) }
}

export async function verifyNative(sourceUrl, track = 0, call = invoke) {
  const info = await call('mpv_open', {sourceUrl,track})
  const session = {sourceUrl,id:info.id}
  try {
    const data = await call('mpv_frame', {...session,width:160,height:90,force:true})
    if ((data.byteLength ?? data.length) !== 160 * 90 * 4 || !(info.duration > 0)) throw Error('原生解码未返回完整画面')
    return info
  } finally { await call('mpv_close',session) }
}

// The normal subtitle/learning, keyboard, PiP and transport controls consume
// this small media interface. Playback time always follows the mpv clock.
export class NativeVideo extends EventTarget {
  constructor(sourceUrl, canvas, info, onError, call = invoke) {
    super()
    this.call = call
    this.session = { sourceUrl, id:info.id }
    this.info = info
    this.gpu = ['cocoa','d3d11'].includes(info.output)
    this.canvas = canvas
    this.ownerDocument = canvas.ownerDocument
    this.onError = onError
    this.videoWidth = info.width
    this.videoHeight = info.height
    this.duration = info.duration
    this.readyState = 0
    this.paused = true
    this.ended = this.closed = this.seeking = this.silent = false
    this.time = this.frames = this.dropped = this.revision = 0
    this.rate = this.level = 1
    this.anchor = performance.now()
    this.pending = Promise.resolve()
  }
  emit(type) { if (!this.closed) this.dispatchEvent(new Event(type)) }
  get currentTime() {
    const elapsed = this.paused || this.seeking ? 0 : Math.min(.25,(performance.now()-this.anchor)/1000)
    return Math.min(this.duration, this.time + elapsed * this.rate)
  }
  set currentTime(value) {
    if (!Number.isFinite(value) || this.closed) return
    this.time = Math.max(0,Math.min(value,this.duration))
    this.seeking = true
    this.seekStarted = performance.now()
    this.ended = false
    this.emit('seeking')
    void this.control('seek',this.time)
    this.wake?.()
  }
  get volume() { return this.level }
  set volume(level) { this.level = level; this.setOutput() }
  get muted() { return this.silent }
  set muted(value) { this.silent = value; this.setOutput() }
  setOutput() { void this.control('volume',this.silent ? 0 : this.level) }
  get playbackRate() { return this.rate }
  set playbackRate(value) { this.rate = value; void this.control('speed',value) }
  async play() {
    if (this.ended) this.currentTime = 0
    if (this.paused) {
      this.paused = false
      this.anchor = performance.now()
      this.emit('play')
      this.wake?.()
      await this.control('pause',false)
    }
  }
  pause() {
    if (this.paused || this.closed) return
    this.time = this.currentTime
    this.paused = true
    this.emit('pause')
    void this.control('pause',true)
  }
  getVideoPlaybackQuality() {
    if (this.gpu) return {droppedVideoFrames:this.dropped}
    return {totalVideoFrames:this.frames+this.dropped, droppedVideoFrames:this.dropped}
  }
  control(type, value) {
    const revision = ++this.revision
    if (type === 'seek') this.lastSeek = revision
    this.pending = this.pending.then(async () => {
      if (this.closed || (type === 'seek' && revision !== this.lastSeek)) return
      const action = type === 'status' ? {type} : {type,value}
      const state = await this.call('mpv_control',{...this.session,action})
      if (this.closed || revision !== this.revision) return
      this.dropped = state.dropped
      // A seek command can return the preceding timestamp. Wait for the next
      // clock sample before updating the stored position.
      if (state.seeking || type === 'seek') {
        this.seekStarted ??= performance.now()
        this.seeking = true
        if (performance.now() - this.seekStarted > 15000) throw Error('视频定位超时，请尝试兼容播放。')
        return
      }
      this.time = state.time
      this.anchor = performance.now()
      if (this.seeking) {
        this.seeking = false
        this.seekStarted = null
        this.resize = true
        this.emit('seeked')
        this.wake?.()
      }
      this.emit('timeupdate')
      if (state.ended && !this.ended) {
        this.ended = true
        this.paused = true
        this.emit('ended')
      }
    }).catch(e => this.fail(e))
    return this.pending
  }
  surfaceCommand(type,value) {
    return this.call('mpv_control',{...this.session,action:{type,value}})
  }
  async draw(force = false) {
    if (this.gpu) {
      // mpv_open already waited for PLAYBACK_RESTART and checked current-vo.
      this.readyState = 4
      return
    }
    const canvas = this.canvas
    const box = canvas.parentElement
    if (!this.size || this.remeasure) {
      this.size = frameSize(this.videoWidth,this.videoHeight,box.clientWidth,box.clientHeight,window.devicePixelRatio)
      this.remeasure = false
    }
    const {width,height} = this.size
    const resize = canvas.width !== width || canvas.height !== height
    const data = await this.call('mpv_frame',{...this.session,width,height,force:force || resize})
    if (this.closed) return
    const pixels = new Uint8ClampedArray(data)
    if (!pixels.length && !resize && !force) return
    if (pixels.length !== width*height*4) throw Error('原生画面不完整')
    if (resize) { canvas.width = width; canvas.height = height }
    canvas.getContext('2d',{alpha:false}).putImageData(new ImageData(pixels,width,height),0,0)
    this.frames++
    this.readyState = 4
  }
  start() {
    this.timer = setInterval(() => {
      if (this.polling || (this.paused && !this.seeking)) return
      this.polling = true
      void this.control('status').finally(() => { this.polling = false })
    },150)
    if (this.gpu) {
      this.surface = connectSurface(this.canvas,(type,value) => this.surfaceCommand(type,value),error => this.fail(error))
      return
    }
    const visible = () => !this.closed && !this.ownerDocument.hidden && !this.offscreen
    const pump = async () => {
      this.frame = 0
      if (!visible()) return
      this.drawing = true
      try {
        const force = !!this.resize
        this.resize = false
        await this.draw(force)
      } catch (e) { this.fail(e); return }
      finally { this.drawing = false }
      this.wake()
    }
    this.wake = () => {
      if (!visible() || this.frame || this.drawing || (this.paused && !this.seeking && !this.resize)) return
      this.frame = requestAnimationFrame(pump)
    }
    this.refresh = () => {
      this.remeasure = this.resize = true
      this.wake()
    }
    this.ownerDocument.addEventListener('visibilitychange',this.refresh)
    if (window.IntersectionObserver) {
      this.intersection = new IntersectionObserver(([entry]) => {
        this.offscreen = !entry.isIntersecting
        this.refresh()
      })
      this.intersection.observe(this.canvas.parentElement)
    }
    this.observer = new ResizeObserver(() => {
      clearTimeout(this.resizeTimer)
      this.resizeTimer = setTimeout(this.refresh,120)
    })
    this.observer.observe(this.canvas.parentElement)
    this.wake()
  }
  fail(error) {
    if (this.closed) return
    this.error = error
    this.close()
    this.onError(error)
  }
  close() {
    if (this.closed) return
    this.closed = true
    this.surface?.close()
    clearInterval(this.timer)
    clearTimeout(this.resizeTimer)
    this.intersection?.disconnect()
    if (this.refresh) this.ownerDocument.removeEventListener('visibilitychange',this.refresh)
    this.observer?.disconnect()
    if (this.frame) cancelAnimationFrame(this.frame)
    void this.call('mpv_close',this.session).catch(() => {})
  }
}
