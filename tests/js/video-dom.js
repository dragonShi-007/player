// Minimal media DOM for testing playback events and NodeView lifecycle without a browser.
export class MediaElement extends EventTarget {
  constructor(tag, ownerDocument) {
    super()
    this.localName = tag; this.ownerDocument = ownerDocument
    this.style = {}
    this.childNodes = []; this.attrs = {}; this.className = ''; this._text = ''; this.scrollTop = 0
    this.clientHeight = 300; this.currentTime = 0; this.paused = true
    this.classList = {
      add: value => { this.className = [...new Set([...this.className.split(' ').filter(Boolean), value])].join(' ') },
      remove: value => { this.className = this.className.split(' ').filter(item => item !== value).join(' ') },
      contains: value => this.className.split(' ').includes(value)
    }
    if (tag === 'video') {
      this.textTracks = []
      const events = new EventTarget()
      for (const method of ['addEventListener', 'removeEventListener', 'dispatchEvent']) this.textTracks[method] = events[method].bind(events)
    }
  }
  get textContent() { return this._text + this.childNodes.map(child => child.textContent).join('') }
  set textContent(value) { this._text = value; this.replaceChildren() }
  append(...nodes) {
    for (const node of nodes) {
      node.parentNode = this; this.childNodes.push(node)
      if (this.localName === 'video' && node.localName === 'track') {
        node.track = { label: node.label, mode: 'disabled' }; this.textTracks.push(node.track)
      }
    }
  }
  replaceChildren(...nodes) { for (const child of [...this.childNodes]) child.remove?.(); this.childNodes = []; this.append(...nodes) }
  insertBefore(node, before) { node.parentNode = this; this.childNodes.splice(this.childNodes.indexOf(before), 0, node) }
  remove() {
    if (!this.parentNode) return
    const parent = this.parentNode
    parent.childNodes.splice(parent.childNodes.indexOf(this), 1)
    if (this.track) parent.textTracks.splice(parent.textTracks.indexOf(this.track), 1)
    this.parentNode = null
  }
  setAttribute(key, value) { this.attrs[key] = value }
  removeAttribute(key) { delete this.attrs[key]; if (key === 'src') this.src = '' }
  getAttribute(key) { return this.attrs[key] ?? null }
  play() { this.paused = false; this.dispatchEvent(new Event('play')); return Promise.resolve() }
  pause() { this.paused = true; this.dispatchEvent(new Event('pause')) }
  load() { this.reloaded = true }
  click() { this.dispatchEvent(new Event('click')) }
  getBoundingClientRect() { return { top: 100, height: 100 } }
  scrollTo(options) { this.lastScroll = options; this.scrollTop = options.top }
}

export function mediaDocument(fetch) {
  const window = new EventTarget()
  window.CustomEvent = CustomEvent; window.fetch = fetch
  const frames = new Map(); let sequence = 0
  window.requestAnimationFrame = handler => { frames.set(++sequence, handler); return sequence }
  window.cancelAnimationFrame = id => frames.delete(id)
  window.stepFrame = () => { const handlers = [...frames.values()]; frames.clear(); for (const handler of handlers) handler() }
  window.frames = frames
  const document = { defaultView: window, createElement: tag => new MediaElement(tag, document),
    createTextNode: text => ({ textContent: text }) }
  return document
}

export const jsonResponse = (body, ok = true) => ({ ok, headers: new Headers({ 'content-type': 'application/json' }), json: async () => body })
