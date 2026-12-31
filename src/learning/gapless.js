// Keep one output clock across Vue track changes. Each PCM block begins at
// the preceding block's exact end, independent of UI polling and timer drift.
import { invoke } from '@tauri-apps/api/core'
import { frequencies } from './playback-options.js'

export const rate = 48000
export function appendBlock(context, destination, bytes, when) {
  const samples = new Float32Array(bytes)
  const frames = samples.length / 2
  const audio = context.createBuffer(2, frames, rate)
  for (let c = 0; c < 2; c++) {
    const channel = audio.getChannelData(c)
    for (let i = 0; i < frames; i++) channel[i] = samples[i * 2 + c]
  }
  const source = context.createBufferSource()
  source.buffer = audio
  source.connect(destination)
  const start = Math.max(when, context.currentTime)
  source.start(start)
  return { source, start, end:start + frames / rate }
}

let transfer
export function claim(path) {
  const player = transfer
  transfer = null
  if (player && player.path === path) return player
  player?.close()
}
export function pass(player) {
  transfer = player
  setTimeout(() => { if (transfer === player) claim(null) }, 1500)
}

export class Gapless {
  constructor() {
    const context = this.context = new AudioContext({sampleRate:rate})
    this.gain = context.createGain()
    this.analyser = context.createAnalyser()
    this.filters = frequencies.map(frequency => {
      const filter = context.createBiquadFilter()
      filter.type = 'peaking'
      filter.frequency.value = frequency
      return filter
    })
    this.filters.reduce((node, filter) => node.connect(filter), this.gain).connect(this.analyser).connect(context.destination)
    this.nodes = new Set()
    this.serial = 0
  }
  sound(volume, bands) {
    this.gain.gain.value = volume * 10 ** (-Math.max(0,...bands)/20)
    this.filters.forEach((filter,i) => { filter.gain.value = bands[i] })
  }
  stopReader() {
    this.serial++
    if (this.id) void invoke('stop_pcm',{ id:this.id }).catch(() => {})
    this.id = null
    this.reading = false
  }
  reset() {
    this.stopReader()
    for (const node of this.nodes) node.stop()
    this.nodes.clear()
    this.next = null
    this.start = this.end = this.boundary = null
    this.failed = false
  }
  close() {
    this.reset()
    void this.context.close().catch(() => {})
  }
  get position() {
    return this.offset + Math.max(0, this.context.currentTime - (this.start ?? this.context.currentTime))
  }
  async startTrack(path, offset = 0) {
    this.reset()
    this.path = path
    this.offset = offset
    await this.pull(path,offset)
    if (this.start == null) throw Error('音频为空')
  }
  async pull(path,offset) {
    if (this.reading) return
    const serial = this.serial
    this.reading = true
    try {
      if (!this.id) {
        const id = await invoke('start_pcm',{path,offset})
        if (serial !== this.serial) return void invoke('stop_pcm',{id}).catch(() => {})
        this.id = id
      }
      const bytes = await invoke('read_pcm',{ id:this.id })
      if (serial !== this.serial) return
      const length = bytes.byteLength ?? bytes.length
      if (length) {
        const {source,start,end} = appendBlock(this.context,this.gain,Array.isArray(bytes) ? Uint8Array.from(bytes).buffer : bytes,this.end ?? this.context.currentTime + .04)
        this.nodes.add(source)
        this.next?.nodes.add(source)
        source.onended = () => this.nodes.delete(source)
        this.start ??= start
        this.end = end
      }
      if (length < rate * 8) {
        this.stopReader()
        if (this.next) this.next.finished = true
        else this.boundary = this.end
      }
    } finally { if (serial === this.serial) this.reading = false }
  }
  tick(nextPath) {
    const now = this.context.currentTime
    if (this.next && this.next.path !== nextPath) {
      // The playlist was edited while the next song was queued.
      this.stopReader()
      for (const node of this.next.nodes) node.stop()
      this.end = this.boundary
      this.next = null
    }
    if (this.boundary != null && now >= this.boundary) {
      if (!this.next || this.end <= this.boundary) return 'ended'
      this.start = this.boundary
      this.boundary = this.next.finished ? this.end : null
      this.path = this.next.path
      this.next = null
      this.offset = 0
      return 'advance'
    }
    if (this.failed && now >= this.end) return 'ended'
    if (this.failed || this.reading || this.end - now > 5 || this.next?.finished) return
    if (this.boundary != null && !this.next) {
      if (!nextPath) return
      this.next = { path:nextPath, nodes:new Set() }
    }
    const serial = this.serial
    void this.pull(this.next?.path || this.path,0).catch(() => {
      if (serial === this.serial) this.failed = true
    })
  }
}
