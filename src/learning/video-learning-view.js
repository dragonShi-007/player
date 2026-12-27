import { learningTime, normalizeTranscript, sourceLanguage, timedIndex, wordParts } from './video-transcript.js'

// Shared by the document's NodeView and the video management dialog.
export class VideoLearningView {
  constructor({ video, id, job = null, document = video.ownerDocument, service }) {
    this.video = video; this.id = id; this.doc = document; this.win = document.defaultView
    this.service = service
    this.controller = new AbortController()
    this.follow = true; this.activeRow = -1; this.activeWord = null; this.rows = []; this.loop = null
    this.studyLanguage = 'en'
    this.pendingLessons = 0
    this.retrying = false
    this.job = job
    this.dom = this.element('section', 'video-learning')
    this.dom.setAttribute('aria-label', '双语字幕与语言学习')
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
      for (const row of this.rows) {
        row.detail.hidden = true; row.loaded = false; row.analysis.textContent = '查看解析'; row.analysis.setAttribute('aria-expanded', 'false')
      }
    })
    studyLabel.append(this.studySelect); header.append(studyLabel)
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
    this.retryButton.hidden = true; header.append(this.retryButton)
    this.content = this.element('div', 'video-learning-content')
    this.status = this.element('p', 'video-learning-status', '正在读取双语字幕…')
    this.status.setAttribute('role', 'status')
    this.list = this.element('div', 'video-learning-list')
    this.list.tabIndex = 0
    this.list.setAttribute('aria-label', '字幕全文，可滚动、点击跳转和查看解析')
    this.list.addEventListener('wheel', () => this.stopFollowing(), { passive: true })
    this.list.addEventListener('touchmove', () => this.stopFollowing(), { passive: true })
    this.list.addEventListener('pointerdown', event => { if (event.target === this.list) this.stopFollowing() })
    this.list.addEventListener('keydown', event => {
      if (['ArrowUp', 'ArrowDown', 'PageUp', 'PageDown', 'Home', 'End'].includes(event.key)) this.stopFollowing()
    })
    this.content.append(this.status, this.list)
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
    if (this.loading) { this.reloadPending = true; return }
    this.loading = true
    try {
      const transcript = this.service ? await this.service.transcript() : normalizeTranscript(await this.json('transcript'))
      if (this.controller.signal.aborted) return
      const first = !this.transcript
      const previousRows = this.rows
      const scroll = this.list.scrollTop
      this.transcript = transcript; this.language = sourceLanguage(transcript.language)
      const hasEnglish = this.language === 'en' || (this.language === 'zh' && transcript.segments.some(row => row.en))
      this.studyLabel.hidden = !hasEnglish || Boolean(this.service && !this.service.analyze)
      this.heading.textContent = this.language === 'zh' && !hasEnglish ? '中文全文' : '字幕全文'
      if (first) { this.studyLanguage = hasEnglish ? this.language : 'zh'; this.studySelect.value = this.studyLanguage }
      this.rows = transcript.segments.map((row, index) => {
        const old = previousRows[index]
        const needsRetry = !transcript.processing && row.translationStatus && row.translationStatus !== 'translated' && !old?.retry
        return old && !needsRetry && (old.row === row || JSON.stringify(old.row) === JSON.stringify(row)) ? old : this.renderRow(row)
      })
      for (const [index, view] of this.rows.entries()) {
        const child = this.list.childNodes[index]
        if (child === view.dom) continue
        if (child) { this.list.insertBefore(view.dom, child); child.remove() }
        else this.list.append(view.dom)
      }
      while (this.list.childNodes.length > this.rows.length) this.list.childNodes[this.list.childNodes.length - 1].remove()
      this.list.scrollTop = scroll
      for (const view of this.rows) {
        view.analysis.disabled = transcript.processing || Boolean(view.row.translationStatus && view.row.translationStatus !== 'translated')
        if (view.retry) view.retry.disabled = transcript.processing || this.retrying
      }
      this.retryButton.hidden = transcript.processing || Boolean(this.service && !this.service.retry) || !transcript.segments.some(row => row.translationStatus && row.translationStatus !== 'translated')
      this.retryButton.disabled = transcript.processing || this.retrying
      if (this.activeRow >= 0 && previousRows[this.activeRow] !== this.rows[this.activeRow]) this.activeRow = -1
      this.updateStatus()
      this.sync(); if (!this.video.paused) this.onPlay()
    } catch (error) {
      if (this.controller.signal.aborted) return
      this.status.textContent = this.job && ['queued', 'extracting', 'transcribing'].includes(this.job.state)
        ? '正在提取原文，提取完成后会在这里显示；翻译结果逐句更新。' : error.message
      if (!this.reloadButton) { this.reloadButton = this.button('重新读取', () => { void this.load() }); this.content.append(this.reloadButton) }
      this.reloadButton.hidden = Boolean(this.job && ['queued', 'extracting', 'transcribing'].includes(this.job.state))
    } finally {
      this.loading = false
      if (this.transcript && this.reloadButton) this.reloadButton.hidden = true
      if (this.reloadPending && !this.controller.signal.aborted) { this.reloadPending = false; void this.load() }
    }
  }
  updateStatus() {
    const { counts, partial, processing, origin } = this.transcript
    // The desktop already shows the live counters next to its cancel button.
    this.status.hidden = Boolean(this.service && processing)
    if (this.status.hidden) return
    const pending = counts.total - counts.translated - counts.failed
    this.status.textContent = partial || counts.failed || pending
      ? `已提取 ${counts.total} 句 · 已翻译 ${counts.translated} 句 · 待完成 ${pending} 句 · 失败跳过 ${counts.failed} 句。${processing ? '正在本机处理，结果会自动更新。' : '可逐句或批量重试未完成的翻译。'}`
      : !this.rows.length ? '没有可显示的字幕。' : !this.rows.some(row => row.words.length)
      ? origin === 'ocr' ? '画面字幕由本地 OCR 提取，按句跟随，请校对文字和时间。'
        : origin === 'embedded' ? '已提取视频原有字幕，按原有句级时间跟随。如需词级高亮，可改用语音识别。'
          : '点击字幕跳转到原句，点击「原句复听」可单独播放这一句。'
      : '点击文字跳转，原文逐词高亮。手动滚动或查看解析后，可点「回到当前字幕」恢复跟随。'
  }
  updateTranslation(index) {
    const previous = this.rows[index]
    if (!previous || this.controller.signal.aborted) return
    const view = this.renderRow(this.transcript.segments[index])
    this.rows[index] = view
    this.list.insertBefore(view.dom, previous.dom)
    previous.dom.remove()
    if (index === this.activeRow) {
      view.dom.classList.add('is-current')
      view.dom.setAttribute('aria-current', 'true')
      this.sync()
    }
    this.updateStatus()
  }
  renderRow(row) {
    const dom = this.element('section', 'video-learning-row')
    const tools = this.element('div', 'video-learning-row-tools')
    tools.append(this.button(learningTime(row.start), () => this.seek(row.start), 'video-learning-time'))
    tools.append(this.button('原句复听', () => { this.seek(row.start); this.loop = { start: row.start, end: row.end } }))
    const analysis = this.button('查看解析', () => { void this.toggleLesson(view) })
    analysis.setAttribute('aria-expanded', 'false'); tools.append(analysis)
    const words = []
    const source = this.language || (this.transcript.language === 'bilingual' ? 'en' : 'text')
    const order = [source, source === 'zh' ? 'en' : 'zh']
    analysis.hidden = Boolean(this.service && !this.service.analyze)
    analysis.disabled = this.transcript.processing || Boolean(row.translationStatus && row.translationStatus !== 'translated')
    dom.append(tools)
    for (const language of order) {
      if (!row[language]) continue
      const line = this.button('', () => this.seek(row.start), `video-learning-line video-learning-${language}`)
      line.setAttribute('lang', language === 'text' ? this.transcript.language : language)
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
    if (pending && !(this.transcript.processing && row.translationStatus === 'pending')) {
      const status = this.element('p', 'video-learning-translation-status', row.translationStatus === 'error'
        ? `已跳过：${row.translationError || '本地翻译失败'}` : row.translationStatus === 'translating' ? '正在翻译…' : '等待翻译')
      dom.append(status)
      if (!this.transcript.processing) {
        retry = this.button('重试这句', () => { void this.retryTranslations(row.id) })
        if (this.service && !this.service.retry) retry.hidden = true
        dom.append(retry)
      }
    }
    const view = { row, dom, words, analysis, detail, retry, loaded: false, loading: false }
    return view
  }
  async retryTranslations(segmentId) {
    if (this.retrying || this.transcript?.processing) return
    this.retrying = true
    this.retryButton.disabled = true
    for (const view of this.rows) if (view.retry) view.retry.disabled = true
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
      for (const view of this.rows) if (view.retry) view.retry.disabled = Boolean(this.transcript?.processing)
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
    const index = timedIndex(this.transcript.segments, time)
    if (index !== this.activeRow) {
      if (this.activeRow >= 0) { this.rows[this.activeRow].dom.classList.remove('is-current'); this.rows[this.activeRow].dom.removeAttribute('aria-current') }
      this.activeRow = index
      if (index >= 0) {
        this.rows[index].dom.classList.add('is-current'); this.rows[index].dom.setAttribute('aria-current', 'true')
        if (this.follow) this.scrollCurrent()
      }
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
    const row = this.rows[this.activeRow]?.dom
    if (!row || this.content.hidden) return
    const listRect = this.list.getBoundingClientRect(), rowRect = row.getBoundingClientRect()
    this.list.scrollTo({ top: this.list.scrollTop + rowRect.top - listRect.top - this.list.clientHeight * 0.3, behavior: this.win.matchMedia?.('(prefers-reduced-motion: reduce)').matches ? 'instant' : 'smooth' })
  }
  async toggleLesson(view) {
    view.detail.hidden = !view.detail.hidden
    view.analysis.textContent = view.detail.hidden ? '查看解析' : '收起解析'
    view.analysis.setAttribute('aria-expanded', String(!view.detail.hidden))
    if (view.detail.hidden) return
    this.stopFollowing()
    if (view.loaded || view.loading) return
    await this.loadLesson(view)
  }
  async loadLesson(view) {
    if (view.loading) return
    view.loading = true
    this.pendingLessons++; this.studySelect.disabled = true
    const language = this.studyLanguage
    view.detail.replaceChildren(this.element('p', '', '本地 AI 正在解析这句话，首次生成可能需要一些时间…'))
    view.detail.setAttribute('aria-busy', 'true')
    try {
      const result = this.service ? await this.service.analyze(view.row.id, language) : await this.json(`segments/${view.row.id}/analysis`, { language })
      if (this.controller.signal.aborted || this.studyLanguage !== language) return
      this.renderLesson(view.detail, result)
      view.loaded = true
    } catch (error) {
      if (!this.controller.signal.aborted && this.studyLanguage === language) view.detail.replaceChildren(this.element('p', '', error.message), this.button('重试解析', () => { void this.loadLesson(view) }))
    } finally {
      view.loading = false; view.detail.removeAttribute('aria-busy')
      this.pendingLessons--; this.studySelect.disabled = this.pendingLessons > 0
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
    this.controller.abort(); this.cancelFrame()
    for (const [event, handler] of this.events()) this.video.removeEventListener(event, handler)
    this.dom.remove()
  }
}
