import { SubtitleWindow } from './subtitle-window.js'
import { learningTime, normalizeTranscript, sourceLanguage, timedIndex, wordParts } from './video-transcript.js'

// Shared by the document's NodeView and the video management dialog.
export class VideoLearningView {
  constructor({ video, id, job = null, document = video.ownerDocument, service }) {
    this.video = video; this.id = id; this.doc = document; this.win = document.defaultView
    // A read-only transcript can only be supplied locally. Never fall back to
    // the document service or retain editing and inference callbacks.
    this.readOnly = !!service?.readOnly
    this.service = this.readOnly ? { transcript: service.transcript } : service
    this.controller = new AbortController()
    this.follow = true; this.activeRow = -1; this.activeWord = null; this.rows = []; this.loop = null
    this.mounted = []
    this.matches = []
    this.matchIndex = -1
    this.studyLanguage = 'en'
    this.lessons = new Map()
    this.pendingLessons = 0
    this.retrying = false
    this.job = job
    this.dom = this.element('section', 'video-learning')
    this.dom.setAttribute('aria-label', this.readOnly ? '字幕全文' : '双语字幕与语言学习')
    const header = this.element('div', 'video-learning-header')
    this.heading = this.element('strong', '', '字幕全文')
    header.append(this.heading)
    const studyLabel = this.element('label', 'video-learning-study', '解析语言 ')
    this.studySelect = this.element('select')
    for (const [value, text] of [['en', '英语'], ['zh', '中文']]) {
      const option = this.element('option', '', text); option.value = value; this.studySelect.append(option)
    }
    this.studySelect.value = this.studyLanguage
    this.studySelect.addEventListener('change', () => {
      this.studyLanguage = this.studySelect.value
      this.lessons.clear()
      for (const row of this.mounted) {
        this.showLesson(row, false)
        row.detail.replaceChildren()
      }
    })
    studyLabel.append(this.studySelect)
    if (!this.readOnly) header.append(studyLabel)
    this.studyLabel = studyLabel
    studyLabel.hidden = Boolean(service && !service.analyze)
    this.followButton = this.button('自动跟随', () => { this.follow = !this.follow; this.updateFollow(); if (this.follow) this.scrollCurrent() })
    this.followButton.setAttribute('aria-pressed', 'true')
    this.toggleButton = this.button('收起全文', () => {
      this.content.hidden = !this.content.hidden
      this.toggleButton.textContent = this.content.hidden ? '展开全文' : '收起全文'
      this.toggleButton.setAttribute('aria-expanded', String(!this.content.hidden))
      if (!this.content.hidden && this.follow) this.scrollCurrent()
    })
    this.toggleButton.setAttribute('aria-expanded', 'true')
    header.append(this.followButton, this.toggleButton)
    this.toggleButton.hidden = Boolean(service)
    this.retryButton = this.button('重试未完成翻译', () => { void this.retryTranslations() })
    this.retryButton.hidden = true
    if (!this.readOnly) header.append(this.retryButton)
    this.content = this.element('div', 'video-learning-content')
    this.status = this.element('p', 'video-learning-status', '正在读取双语字幕…')
    this.status.setAttribute('role', 'status')
    this.list = this.element('div', 'video-learning-list')
    this.list.tabIndex = 0
    this.list.setAttribute('aria-label', this.readOnly ? '字幕全文，可滚动和点击跳转' : '字幕全文，可滚动、点击跳转和查看解析')
    this.list.addEventListener('wheel', () => this.stopFollowing(), { passive: true })
    this.list.addEventListener('touchmove', () => this.stopFollowing(), { passive: true })
    this.list.addEventListener('pointerdown', event => { if (event.target === this.list) this.stopFollowing() })
    this.list.addEventListener('keydown', event => {
      if (['ArrowUp', 'ArrowDown', 'PageUp', 'PageDown', 'Home', 'End'].includes(event.key)) this.stopFollowing()
    })
    this.rowHost = this.element('div', 'video-learning-rows')
    this.list.append(this.rowHost)
    this.list.addEventListener('scroll', () => {
      if (this.renderWindow()) this.sync()
    }, { passive: true })
    if (this.win.ResizeObserver) {
      this.observer = new this.win.ResizeObserver(entries => this.resizeRows(entries))
      this.observer.observe(this.list)
    }
    this.content.append(this.createSearch(), this.status, this.list)
    this.dom.append(header, this.content)
    this.tick = () => {
      this.sync()
      if (!this.video.paused && !this.video.ended && !this.controller.signal.aborted) this.schedule()
    }
    this.onPlay = () => { this.cancelFrame(); this.tick() }
    this.onSeek = () => {
      if (this.loop && (this.video.currentTime < this.loop.start - 0.05 || this.video.currentTime >= this.loop.end)) this.loop = null
      this.sync()
    }
    this.onPause = () => { this.cancelFrame(); this.sync() }
    this.onTime = () => this.sync()
    for (const [event, handler] of this.events()) video.addEventListener(event, handler)
    void this.load()
  }
  element(tag, className = '', text) {
    const element = this.doc.createElement(tag)
    if (className) element.className = className
    if (text !== undefined) element.textContent = text
    return element
  }
  button(text, action, className = '') {
    const button = this.element('button', className, text)
    button.type = 'button'; button.addEventListener('click', action)
    return button
  }
  events() { return [['play', this.onPlay], ['pause', this.onPause], ['ended', this.onPause], ['seeking', this.onSeek], ['timeupdate', this.onTime], ['loadedmetadata', this.onTime]] }
  async json(suffix, body) {
    const timeout = AbortSignal.timeout(body === undefined ? 20000 : 370000)
    const response = await this.win.fetch(`/__learn-site/video-subtitles/jobs/${this.id}/${suffix}`, {
      method: body === undefined ? 'GET' : 'POST', cache: 'no-store',
      headers: body === undefined ? undefined : { 'Content-Type': 'application/json' },
      body: body === undefined ? undefined : JSON.stringify(body),
      signal: AbortSignal.any([this.controller.signal, timeout])
    })
    if (!response.headers.get('content-type')?.includes('application/json')) throw new Error('本地字幕服务不可用，请使用 npm run dev')
    const result = await response.json()
    if (!response.ok) throw new Error(result.error || '请求失败')
    return result
  }
  updateJob(job) {
    const previous = this.job
    this.job = job
    if (!previous || ['state', 'progress', 'detail', 'subtitleRevision'].some(key => previous[key] !== job[key])) void this.load()
  }
  async load() {
    if (this.controller.signal.aborted) return
    if (this.loading) { this.reloadPending = true; return }
    this.loading = true
    try {
      const transcript = this.service ? await this.service.transcript() : normalizeTranscript(await this.json('transcript'))
      if (this.controller.signal.aborted) return
      const first = !this.transcript
      this.transcript = transcript; this.language = sourceLanguage(transcript.language)
      const hasEnglish = this.language === 'en' || (this.language === 'zh' && transcript.segments.some(row => row.en))
      this.studyLabel.hidden = !hasEnglish || Boolean(this.service && !this.service.analyze)
      this.heading.textContent = this.language === 'zh' && !hasEnglish ? '中文全文' : '字幕全文'
      if (first) { this.studyLanguage = hasEnglish ? this.language : 'zh'; this.studySelect.value = this.studyLanguage }
      if (!this.window || this.window.count > transcript.segments.length) {
        this.window = new SubtitleWindow(transcript.segments.length)
      } else this.window.grow(transcript.segments.length)
      this.rows.length = this.window.count
      this.renderWindow(true)
      this.findMatches(false)
      this.retryButton.hidden = transcript.processing || Boolean(this.service && !this.service.retry) || !transcript.segments.some(row => row.translationStatus && row.translationStatus !== 'translated')
      this.retryButton.disabled = transcript.processing || this.retrying
      this.updateStatus()
      this.sync(); if (!this.video.paused) this.onPlay()
    } catch (error) {
      if (this.controller.signal.aborted) return
      this.status.textContent = this.job && ['queued', 'extracting', 'transcribing'].includes(this.job.state)
        ? '正在识别原文，识别结果会显示在这里。' : error.message
      if (!this.reloadButton) { this.reloadButton = this.button('重新读取', () => { void this.load() }); this.content.append(this.reloadButton) }
      this.reloadButton.hidden = Boolean(this.job && ['queued', 'extracting', 'transcribing'].includes(this.job.state))
    } finally {
      this.loading = false
      if (this.transcript && this.reloadButton) this.reloadButton.hidden = true
      if (this.reloadPending && !this.controller.signal.aborted) { this.reloadPending = false; void this.load() }
    }
  }
  updateStatus() {
    if (this.readOnly) {
      this.status.hidden = true
      return
    }
    const { counts, partial, processing, origin } = this.transcript
    // The desktop already shows the live counters next to its cancel button.
    this.status.hidden = Boolean(this.service && processing)
    if (this.status.hidden) return
    const pending = counts.total - counts.translated - counts.failed
    this.status.textContent = partial || counts.failed || pending
      ? `已提取 ${counts.total} 句 · 已翻译 ${counts.translated} 句 · 待完成 ${pending} 句 · 失败跳过 ${counts.failed} 句。${processing ? '正在本机处理，结果会自动更新。' : '可逐句或批量重试未完成的翻译。'}`
      : !this.rows.length ? '没有可显示的字幕。' : !this.transcript.segments.some(row => row.words.length)
      ? origin === 'ocr' ? '画面字幕由本地 OCR 提取，按句跟随，请校对文字和时间。'
        : origin === 'embedded' ? '已提取视频原有字幕，按原有句级时间跟随。如需词级高亮，可改用语音识别。'
          : '点击字幕跳转到原句，点击「原句复听」可单独播放这一句。'
      : '点击文字跳转，原文逐词高亮。手动滚动或查看解析后，可点「回到当前字幕」恢复跟随。'
  }
  createSearch() {
    const bar = this.element('div', 'video-learning-search')
    this.search = this.element('input')
    this.search.type = 'search'
    if (this.readOnly) {
      this.search.autocomplete = 'off'
      this.search.spellcheck = false
    }
    this.search.placeholder = '搜索原文或译文'
    this.search.setAttribute('aria-label', this.search.placeholder)
    this.search.addEventListener('input', () => this.findMatches(true))
    this.search.addEventListener('keydown', event => {
      if (event.key === 'Enter' && !event.isComposing) {
        event.preventDefault()
        this.moveMatch(event.shiftKey ? -1 : 1)
      }
    })
    this.counter = this.element('span')
    this.counter.setAttribute('aria-live', 'polite')
    this.back = this.button('↑', () => this.moveMatch(-1))
    this.forward = this.button('↓', () => this.moveMatch(1))
    this.back.setAttribute('aria-label', '上一条匹配')
    this.forward.setAttribute('aria-label', '下一条匹配')
    bar.append(this.search, this.counter, this.back, this.forward)
    return bar
  }
  matchesTerm(index, term) {
    const row = this.transcript.segments[index]
    return [row.text, row.zh, row.en].some(text => text.toLowerCase().includes(term))
  }
  findMatches(jump, from = 0) {
    const term = this.search.value?.trim().toLowerCase()
    const current = this.matches[this.matchIndex]
    if (!from) this.matches = []
    const count = this.matches.length
    if (term && this.transcript) {
      for (let i = from; i < this.window.count; i++) {
        if (this.matchesTerm(i, term)) this.matches.push(i)
      }
    }
    if (from && count === this.matches.length) return
    if (!from) this.matchIndex = jump ? 0 : Math.max(0, this.matches.indexOf(current))
    this.back.disabled = this.forward.disabled = !this.matches.length
    this.counter.textContent = term ? '无匹配' : ''
    this.moveMatch(0, jump)
  }
  updateMatch(index) {
    const term = this.search.value?.trim().toLowerCase()
    if (!term || index >= this.window.count) return
    // Translation changes one row. Preserve the selected hit even on out-of-order retries.
    let lo = 0, hi = this.matches.length
    while (lo < hi) {
      const mid = (lo + hi) >>> 1
      if (this.matches[mid] < index) lo = mid + 1
      else hi = mid
    }
    const hit = this.matchesTerm(index, term)
    if (hit === (this.matches[lo] === index)) return
    if (hit) {
      if (this.matches.length && lo <= this.matchIndex) this.matchIndex++
      this.matches.splice(lo, 0, index)
    } else {
      this.matches.splice(lo, 1)
      if (lo < this.matchIndex) this.matchIndex--
      else if (lo === this.matchIndex) this.matchIndex = 0
    }
    this.back.disabled = this.forward.disabled = !this.matches.length
    if (!this.matches.length) this.counter.textContent = '无匹配'
    this.moveMatch(0, false)
  }
  moveMatch(step, jump = true) {
    const count = this.matches.length
    if (count) {
      this.matchIndex = (this.matchIndex + step + count) % count
      this.counter.textContent = `${this.matchIndex + 1} / ${count}`
      if (jump) {
        this.stopFollowing()
        this.scrollToIndex(this.matches[this.matchIndex])
      }
    }
    for (const view of this.mounted) this.markRow(view)
  }
  markRow(view) {
    const id = view.row.id
    const current = id === this.activeRow
    view.dom.classList[current ? 'add' : 'remove']('is-current')
    if (current) view.dom.setAttribute('aria-current', 'true')
    else view.dom.removeAttribute('aria-current')
    view.dom.classList[this.matches[this.matchIndex] === id ? 'add' : 'remove']('is-match')
  }
  resizeRows(entries) {
    if (!this.window || this.controller.signal.aborted) return
    const changes = []
    for (const { target } of entries) {
      if (target !== this.list && this.rows[target.rowIndex]?.dom === target) {
        changes.push([target.rowIndex, target.getBoundingClientRect().height])
      }
    }
    const top = this.window.measure(changes, this.list.scrollTop)
    if (top !== null) {
      // The browser may already have clamped scrollTop when the last rows
      // turned out to be shorter than estimated. Don't subtract that delta twice.
      const atEnd = this.end === this.window.count && this.list.scrollTop > 0 &&
        this.list.scrollHeight - this.list.clientHeight - this.list.scrollTop < 1
      this.padWindow()
      this.list.scrollTop = atEnd ? this.list.scrollHeight : top
    }
    if (this.renderWindow()) this.sync()
  }
  padWindow() {
    const { offsets, count } = this.window
    this.rowHost.style.paddingTop = `${offsets[this.start]}px`
    this.rowHost.style.paddingBottom = `${offsets[count] - offsets[this.end]}px`
  }
  renderWindow(force = false) {
    if (!this.window) return false
    const scroll = this.list.scrollTop
    const [start, end] = this.window.range(scroll, this.list.clientHeight)
    if (!force && this.start === start && this.end === end) return false
    this.start = start
    this.end = end
    const { segments, processing } = this.transcript
    for (const view of this.mounted) {
      const id = view.row.id
      if (id < start || id >= end) {
        this.observer?.unobserve(view.dom)
        view.dom.remove()
        if (id < segments.length) this.rows[id] = undefined
      }
    }
    this.mounted = []
    for (let i = start; i < end; i++) {
      const row = segments[i]
      let view = this.rows[i]
      const needsRetry = !this.readOnly && !processing && row.translationStatus && row.translationStatus !== 'translated' && !view?.retry
      if (!view || needsRetry || (view.row !== row && JSON.stringify(view.row) !== JSON.stringify(row))) {
        if (view) {
          this.observer?.unobserve(view.dom)
          view.dom.remove()
        }
        view = this.rows[i] = this.renderRow(row)
        view.dom.rowIndex = i
        this.observer?.observe(view.dom)
      }
      view.analysis.disabled = processing || Boolean(row.translationStatus && row.translationStatus !== 'translated')
      if (view.retry) view.retry.disabled = processing || this.retrying
      this.markRow(view)
      this.mounted.push(view)
      const child = this.rowHost.childNodes[i - start]
      if (!child) this.rowHost.append(view.dom)
      else if (child !== view.dom) this.rowHost.insertBefore(view.dom, child)
    }
    this.padWindow()
    if (this.list.scrollTop !== scroll) this.list.scrollTop = scroll
    return true
  }
  appendRows() {
    if (!this.window || this.appendFrame != null || this.controller.signal.aborted) return
    // Whisper often yields several sentences in the same decoding window.
    // Apply them together on the next frame, even while playback is paused.
    this.appendFrame = this.win.requestAnimationFrame(() => {
      this.appendFrame = null
      const previous = this.window.count
      const count = this.transcript.segments.length
      if (count <= previous) return
      this.window.grow(count)
      this.rows.length = count
      if (!this.renderWindow()) this.padWindow()
      if (this.search.value) this.findMatches(false, previous)
      this.sync()
    })
  }
  updateTranslation(index) {
    if (this.controller.signal.aborted) return
    if (this.rows[index]) {
      this.renderWindow(true)
      this.sync()
    }
    if (this.search.value) this.updateMatch(index)
    this.updateStatus()
  }
  renderRow(row) {
    const dom = this.element('section', 'video-learning-row')
    const tools = this.element('div', 'video-learning-row-tools')
    tools.append(this.button(learningTime(row.start), () => this.seek(row.start), 'video-learning-time'))
    tools.append(this.button('原句复听', () => { this.seek(row.start); this.loop = { start: row.start, end: row.end } }))
    if (this.service?.edit && !this.transcript.processing) tools.append(this.button('编辑', () => this.service.edit(row.id)))
    const analysis = this.button('查看解析', () => { void this.toggleLesson(view) })
    analysis.setAttribute('aria-expanded', 'false')
    if (!this.readOnly) tools.append(analysis)
    const words = []
    const source = sourceLanguage(row.language) || this.language || (this.transcript.language === 'bilingual' ? 'en' : 'text')
    const order = [source, source === 'zh' ? 'en' : 'zh']
    analysis.hidden = Boolean(this.service && !this.service.analyze)
    analysis.disabled = this.transcript.processing || Boolean(row.translationStatus && row.translationStatus !== 'translated')
    dom.append(tools)
    for (const language of order) {
      if (!row[language] || (language !== source && row[language] === row[source])) continue
      const line = this.button('', () => this.seek(row.start), `video-learning-line video-learning-${language}`)
      if (this.service?.edit && !this.transcript.processing) line.addEventListener('dblclick', () => this.service.edit(row.id))
      line.setAttribute('lang', language === 'text' ? row.language || this.transcript.language : language)
      if (language === source) {
        for (const part of wordParts(row, language)) {
          const span = this.element('span', part.start === undefined ? '' : 'video-learning-word', part.text)
          if (part.start !== undefined) {
            span.addEventListener('click', event => { event.stopPropagation(); this.seek(part.start) })
            span.title = `${learningTime(part.start)} · 点击跳转到这个词`
            words.push({ ...part, dom: span })
          }
          line.append(span)
        }
      } else line.textContent = row[language]
      dom.append(line)
    }
    const detail = this.element('div', 'video-learning-lesson')
    detail.hidden = true; dom.append(detail)
    let retry
    const pending = row.translationStatus && row.translationStatus !== 'translated'
    if (!this.readOnly && pending && !(this.transcript.processing && row.translationStatus === 'pending')) {
      const status = this.element('p', 'video-learning-translation-status', row.translationStatus === 'error'
        ? `已跳过：${row.translationError || '本地翻译失败'}` : row.translationStatus === 'translating' ? '正在翻译…' : '等待翻译')
      dom.append(status)
      if (!this.transcript.processing) {
        retry = this.button('重试这句', () => { void this.retryTranslations(row.id) })
        if (this.service && !this.service.retry) retry.hidden = true
        dom.append(retry)
      }
    }
    const view = { row, dom, words, analysis, detail, retry }
    const lesson = this.lessons.get(row.id)
    if (lesson) {
      if (lesson.text === row.text && lesson.zh === row.zh && lesson.en === row.en) {
        this.showLesson(view, lesson.open)
        this.updateLesson(view, lesson)
      } else this.lessons.delete(row.id)
    }
    return view
  }
  async retryTranslations(segmentId) {
    if (this.readOnly || this.retrying || this.transcript?.processing) return
    this.retrying = true
    this.retryButton.disabled = true
    for (const view of this.mounted) if (view.retry) view.retry.disabled = true
    try {
      if (this.service) {
        await this.service.retry(segmentId)
        if (!this.controller.signal.aborted) await this.load()
        return
      }
      const job = await this.json('retry', segmentId === undefined ? {} : { segmentId })
      if (this.controller.signal.aborted) return
      this.updateJob(job)
      this.win.dispatchEvent(new this.win.CustomEvent('local-video-updated', { detail: this.id }))
    } catch (error) {
      if (!this.controller.signal.aborted) this.status.textContent = error.message
    } finally {
      this.retrying = false
      this.retryButton.disabled = Boolean(this.transcript?.processing)
      for (const view of this.mounted) if (view.retry) view.retry.disabled = Boolean(this.transcript?.processing)
    }
  }
  seek(time) {
    this.loop = null
    this.video.currentTime = time
    this.sync()
    try { this.video.play()?.catch(() => {}) } catch {}
  }
  sync() {
    if (!this.transcript) return
    const time = this.video.currentTime
    if (this.loop && time >= this.loop.end) {
      this.loop = null
      this.video.pause()
    }
    const timed = timedIndex(this.transcript.segments, time)
    const index = timed < this.window.count ? timed : -1
    if (index !== this.activeRow) {
      const previous = this.rows[this.activeRow]
      this.activeRow = index
      if (previous) this.markRow(previous)
      if (this.rows[index]) this.markRow(this.rows[index])
      if (index >= 0 && this.follow) this.scrollCurrent()
    }
    const words = this.rows[index]?.words || []
    const active = words[timedIndex(words, time)]?.dom || null
    if (active !== this.activeWord) {
      this.activeWord?.classList.remove('is-speaking')
      active?.classList.add('is-speaking')
      this.activeWord = active
    }
  }
  schedule() {
    if (this.win.requestAnimationFrame) this.frame = this.win.requestAnimationFrame(this.tick)
  }
  cancelFrame() { if (this.frame != null) this.win.cancelAnimationFrame?.(this.frame); this.frame = null }
  stopFollowing() { this.follow = false; this.updateFollow() }
  updateFollow() {
    this.followButton.textContent = this.follow ? '自动跟随' : '回到当前字幕'
    this.followButton.setAttribute('aria-pressed', String(this.follow))
  }
  scrollCurrent() {
    if (this.activeRow >= 0) this.scrollToIndex(this.activeRow)
  }
  scrollToIndex(index) {
    if (!this.window || this.content.hidden) return
    const distant = !this.rows[index]
    if (distant) {
      this.list.scrollTop = Math.max(0, this.window.offsets[index] - this.list.clientHeight * 0.3)
      if (this.renderWindow()) this.sync()
    }
    const row = this.rows[index]?.dom
    if (!row) return
    const listRect = this.list.getBoundingClientRect(), rowRect = row.getBoundingClientRect()
    const top = this.list.scrollTop + rowRect.top - listRect.top - this.list.clientHeight * 0.3
    if (distant || this.win.matchMedia?.('(prefers-reduced-motion: reduce)').matches) this.list.scrollTop = Math.max(0, top)
    else this.list.scrollTo({ top, behavior: 'smooth' })
  }
  showLesson(view, open) {
    view.detail.hidden = !open
    view.analysis.textContent = open ? '收起解析' : '查看解析'
    view.analysis.setAttribute('aria-expanded', String(open))
  }
  async toggleLesson(view) {
    if (this.readOnly) return
    const open = view.detail.hidden
    this.showLesson(view, open)
    const lesson = this.lessons.get(view.row.id)
    if (lesson) lesson.open = open
    if (!open) return
    this.stopFollowing()
    if (lesson?.result || lesson?.loading) return
    await this.loadLesson(view)
  }
  updateLesson(view, lesson) {
    if (lesson.loading) {
      view.detail.setAttribute('aria-busy', 'true')
      view.detail.replaceChildren(this.element('p', '', '本地 AI 正在解析这句话，首次生成可能需要一些时间…'))
      return
    }
    view.detail.removeAttribute('aria-busy')
    if (lesson.result) this.renderLesson(view.detail, lesson.result)
    else view.detail.replaceChildren(this.element('p', '', lesson.error), this.button('重试解析', () => { void this.loadLesson(view) }))
  }
  async loadLesson(view) {
    // Only keep the data. The row may be recycled before inference finishes.
    const { id, text, zh, en } = view.row
    if (this.lessons.get(id)?.loading) return
    const lesson = { text, zh, en, open: true, loading: true }
    this.lessons.set(id, lesson)
    this.updateLesson(view, lesson)
    this.pendingLessons++; this.studySelect.disabled = true
    const language = this.studyLanguage
    try {
      lesson.result = this.service ? await this.service.analyze(id, language) : await this.json(`segments/${id}/analysis`, { language })
    } catch (error) {
      lesson.error = error.message || '解析失败'
    } finally {
      lesson.loading = false
      this.pendingLessons--; this.studySelect.disabled = this.pendingLessons > 0
      if (this.lessons.get(id) === lesson && this.rows[id]) this.updateLesson(this.rows[id], lesson)
    }
  }
  renderLesson(container, { lesson, model, language = this.studyLanguage }) {
    container.replaceChildren()
    if (!Array.isArray(lesson.paragraphs)) {
      container.append(this.element('p', '', '解析方式已更新，请重启 npm run dev 并刷新页面后重试。'))
      return
    }
    if (language !== this.language) {
      container.append(this.element('p', 'video-learning-footnote', `解析针对${language === 'zh' ? '中文' : '英文'}译句；复听播放的是视频原声。`))
    }
    const prose = this.element('div', 'video-learning-prose')
    for (const paragraph of lesson.paragraphs) prose.append(this.element('p', '', paragraph))
    container.append(prose)
    for (const item of lesson.examples) {
      const block = this.element('blockquote', 'video-learning-example')
      block.append(this.element('p', '', item.en), this.element('p', 'video-learning-example-zh', item.zh))
      container.append(block)
    }
    container.append(this.element('p', 'video-learning-footnote', `本地 ${model} · 读法根据文字给出，可结合原句复听练习。`))
  }
  destroy() {
    this.lessons.clear()
    if (this.appendFrame != null) this.win.cancelAnimationFrame(this.appendFrame)
    this.observer?.disconnect()
    this.controller.abort(); this.cancelFrame()
    for (const [event, handler] of this.events()) this.video.removeEventListener(event, handler)
    this.dom.remove()
    if (this.readOnly) {
      this.search.value = ''
      this.dom.replaceChildren()
      this.rowHost.replaceChildren()
      this.rows = []
      this.mounted = []
      this.activeWord = this.transcript = this.window = null
      this.service = null
    }
  }
}
