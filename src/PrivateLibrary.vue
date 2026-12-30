<script setup>
import { computed, nextTick, watch, onMounted, onBeforeUnmount, ref, shallowRef } from 'vue'
import { Channel, convertFileSrc, invoke } from '@tauri-apps/api/core'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { listen } from '@tauri-apps/api/event'
import dialogPolyfill from 'dialog-polyfill'
import { bytes, clock } from './learning/media-format.js'
import { preparePrivateVideo, restorePrivateRecords, privateRecords, privateCaptions, privateLines } from './learning/private-media.js'
import { timedIndex } from './learning/video-transcript.js'
import Icon from './Icon.vue'

const props = defineProps({ source: Object, available: Function, moved: Function, notice: Function })
const emit = defineEmits(['close', 'library', 'restored'])
const box = ref(null), screen = ref(null), video = ref(null), input = ref(null)
const available = ref(false)
const setup = ref(false), unlocked = ref(false), password = ref(''), repeat = ref('')
const error = ref(''), note = ref(''), task = ref(''), progress = ref(0)
const manage = shallowRef(null), nextPassword = ref(''), muted = ref(false)
const selected = shallowRef(props.source), items = shallowRef([]), current = shallowRef(null)
const forceConvert = ref(false), conversionPrompt = shallowRef(null)
function answerConversion(allow) {
  conversionPrompt.value?.(allow)
  conversionPrompt.value = null
}
function cancelSelection() {
  answerConversion(false)
  selected.value = null
  forceConvert.value = false
}
function chooseFromLibrary() {
  close()
  emit('library')
}
const captions = shallowRef([]), choice = ref(0), playing = ref(false), time = ref(0), duration = ref(0)
const lines = computed(() => privateLines(captions.value[choice.value], time.value))
const showText = ref(false), transcriptList = ref(null)
const resolution = ref(''), controlsHidden = ref(false)
const expanded = ref(false)
let controlsTimer, ownsFullscreen = false, switchingScreen = false
function updateResolution() {
  const el = video.value
  resolution.value = el?.videoWidth && el.videoHeight ? el.videoWidth + ' × ' + el.videoHeight : ''
}
function revealControls() {
  clearTimeout(controlsTimer)
  controlsHidden.value = false
  if (expanded.value && playing.value) {
    controlsTimer = setTimeout(() => {
      if (CSS.supports('selector(:focus-visible)') && screen.value?.querySelector(':focus-visible')) return
      controlsHidden.value = true
    }, 2500)
  }
}
const rows = computed(() => captions.value[choice.value]?.data.segments || [])
const activeLine = computed(() => timedIndex(rows.value, time.value))
watch([activeLine, showText, choice], () => {
  const list = transcriptList.value
  const row = list?.children[activeLine.value]
  if (row) list.scrollTop = row.offsetTop - (list.clientHeight - row.clientHeight) / 2
}, { flush:'post' })
let ticket = '', closed = false, stop, probe, lastSave = 0
const access = (command, params = {}) => invoke(command, { ...params, ticket })
function discard(element) {
  if (!element) return
  element.pause()
  element.removeAttribute('src')
  element.load()
}
function releasePlayback() {
  if (ownsFullscreen) void getCurrentWindow().setFullscreen(false).catch(() => {})
  ownsFullscreen = expanded.value = false
  const element = video.value
  if (element) element.hidden = true
  discard(element)
  current.value = null
  // Release the decoded tracks as well as Vue's active line and list.
  for (const track of captions.value) {
    track.name = ''
    track.data.segments.length = 0
  }
  clearTimeout(controlsTimer)
  controlsHidden.value = false
  resolution.value = ''
  showText.value = false
  captions.value = []
  time.value = duration.value = choice.value = 0
  playing.value = false
}
function close() {
  if (closed) return
  closed = true
  void invoke('vault_lock').catch(() => {})
  releasePlayback()
  probe?.cancel()
  ticket = password.value = repeat.value = nextPassword.value = ''
  manage.value = null
  items.value = []
  error.value = note.value = ''
  for (const field of box.value?.querySelectorAll('input[type=password]') || []) field.value = ''
  cancelSelection()
  if (stop) void Promise.resolve(stop()).catch(() => {})
  void invoke('playback_load', { playing:false }).catch(() => {})
  box.value?.close()
  emit('close')
}
function blur() {
  close()
}
function hide() {
  if (document.hidden) close()
}
onMounted(async () => {
  if (!box.value.showModal) {
    box.value.classList.add('dialog-fallback')
    dialogPolyfill.registerDialog(box.value)
  }
  box.value.showModal()
  window.addEventListener('resize',checkWindow)
  window.addEventListener('pagehide',close)
  window.addEventListener('blur',blur)
  document.addEventListener('visibilitychange',hide)
  try {
    stop = await listen('vault-locked',close)
    if (closed) return stop()
    setup.value = !(await invoke('vault_exists'))
    available.value = true
    input.value?.focus()
  } catch (e) { error.value = e.message || String(e) }
})
onBeforeUnmount(() => {
  window.removeEventListener('resize',checkWindow)
  window.removeEventListener('pagehide',close)
  window.removeEventListener('blur',blur)
  document.removeEventListener('visibilitychange',hide)
  close()
})
async function run(label, action) {
  if (task.value || closed) return
  task.value = label
  note.value = error.value = ''
  try { await action() }
  catch (e) { if (!closed) error.value = e.message || String(e) }
  finally { task.value = '' }
}
async function load() {
  const result = await access('vault_list')
  if (closed) return
  items.value = result.items
  if (result.damaged) error.value = result.damaged + ' 个文件无法验证，已保留密文'
}
async function unlock() {
  if (!available.value) return
  if (setup.value && password.value !== repeat.value) throw Error('两次输入的密码不一致')
  const request = invoke('vault_unlock', { password:password.value, setup:setup.value })
  password.value = repeat.value = ''
  const value = await request
  if (closed) return
  ticket = value
  unlocked.value = true
  await load()
}
function startManage(item) {
  password.value = repeat.value = nextPassword.value = error.value = note.value = ''
  manage.value = item
}
async function update() {
  if (manage.value.restore) {
    progress.value = 0
    task.value = '验证并移出'
    const request = access('vault_restore', { id:manage.value.id, password:password.value,
      progress:new Channel(n => { progress.value = n }) })
    password.value = ''
    const result = await request
    try { restorePrivateRecords(result.item, result.edits) }
    catch { props.notice('视频已移回，浏览器存储不足，无法还原校对或字幕选择。') }
    emit('restored')
    const message = result.removed ? '已移回普通视频库' : '已移回普通视频库，但加密副本未完全删除，请检查隐私库。'
    if (closed) return props.notice(message)
    manage.value = null
    await load()
    note.value = message
    return
  }
  const deleting = !!manage.value.id
  if (!deleting && repeat.value !== nextPassword.value) throw Error('两次输入的新密码不一致')
  const request = access('vault_manage', { password:password.value, newPassword:deleting ? null : nextPassword.value,
    removeId:manage.value.id || null })
  password.value = repeat.value = nextPassword.value = ''
  await request
  if (closed) return
  manage.value = null
  await load()
  note.value = deleting ? '已永久删除' : '密码已更新'
}
function testPlayback(route) {
  return new Promise(resolve => {
    const element = document.createElement('video')
    const timer = setTimeout(() => finish(false), 30000)
    function finish(ok) {
      clearTimeout(timer)
      element.onloadeddata = element.onerror = null
      discard(element)
      probe = null
      resolve(ok)
    }
    probe = { cancel: () => finish(false) }
    element.muted = true
    element.preload = 'auto'
    element.playsInline = true
    element.onloadeddata = () => finish(element.videoWidth > 0 && element.videoHeight > 0)
    element.onerror = () => finish(false)
    element.src = convertFileSrc(route, 'vault')
    element.load()
  })
}
async function move() {
  const item = selected.value
  if (item.id && !props.available(item)) throw Error('请先结束这个视频的播放和后台任务')
  const channel = () => new Channel(n => { progress.value = n })
  try {
    if (!item.id) throw Error('请从普通视频库选择视频')
    const { edits, forget } = privateRecords(item)
    const route = await preparePrivateVideo({
      transcode:forceConvert.value,
      confirmTranscode() {
        return new Promise(resolve => { conversionPrompt.value = resolve })
      },
      locked:() => closed,
      stage({ transcode, retry }) {
        progress.value = 0
        task.value = transcode ? '转码并加密' : '加密视频'
        return access('vault_stage', {
          library:item.id, preferences:edits, progress:channel(), transcode, retry
        })
      },
      playable(route) {
        task.value = '验证播放'
        return testPlayback(route)
      },
      discard:route => access('vault_finish', { route, commit:false, progress:new Channel() })
    })
    if (!route || closed) return
    task.value = '校验并移入'
    const removed = await access('vault_finish', { route, commit:true, progress:channel() })
    props.moved(item)
    if (item.id || item.positionKey) {
      try { forget() } catch { props.notice('已加密移入，本机旧校对记录清理失败。') }
    }
    if (!removed) {
      const text = '加密副本已保存，但原文件或配套数据未完全移除，请检查源目录。'
      if (closed) props.notice(text)
      else error.value = text
    } else note.value = '已移入隐私库'
    if (!closed) await load()
  } catch (err) {
    if (closed && task.value === '校验并移入') props.notice('移入未完成，请检查源目录。')
    throw err
  } finally {
    cancelSelection()
    progress.value = 0
  }
}
function changePlaying(value) {
  playing.value = value
  revealControls()
  void invoke('playback_load', { playing:value }).catch(() => {})
}
async function play(item) {
  const data = await access('vault_play',{id:item.id})
  if (closed) return
  captions.value = privateCaptions(data.records, data.track)
  choice.value = 0
  muted.value = false
  time.value = duration.value = 0
  lastSave = Date.now()
  current.value = { id:item.id, title:item.title, position:data.position, route:data.route, convertedSeconds:data.convertedSeconds }
  await nextTick()
  if (closed) return
  video.value.src = convertFileSrc(data.route,'vault')
  video.value.load()
  screen.value.focus()
}
function ready() {
  const el = video.value
  if (!current.value || !el) return
  updateResolution()
  duration.value = Number.isFinite(el.duration) && el.duration > 0 ? el.duration : current.value.convertedSeconds || 0
  if (current.value.position > 0 && current.value.position < duration.value) el.currentTime = current.value.position
  el.play().catch(() => {})
}
function save(final = false) {
  if (!current.value || closed) return
  lastSave = Date.now()
  const at = video.value?.ended ? 0 : video.value?.currentTime ?? time.value
  return access('vault_position',{ route:current.value.route, time:at, close:final })
    .catch(() => { if (!closed) error.value = '未能保存加密进度' })
}
function tick() {
  if (!video.value) return
  time.value = video.value.currentTime
  if (Date.now()-lastSave>5000) void save()
}
function back() {
  const old = current.value
  if (!old) return
  void save(true)
  items.value = items.value.map(item => item.id === old.id ? { ...item, position:time.value } : item)
  releasePlayback()
  changePlaying(false)
}
function screenChanged() {
  expanded.value = !!screen.value && document.fullscreenElement === screen.value
  revealControls()
}
async function checkWindow() {
  if (!expanded.value || document.fullscreenElement || switchingScreen) return
  // macOS also allows leaving native fullscreen via window controls.
  const active = await getCurrentWindow().isFullscreen().catch(() => null)
  if (active === false && !switchingScreen && !document.fullscreenElement) {
    ownsFullscreen = expanded.value = false
    revealControls()
  }
}
async function fullscreen() {
  if (switchingScreen) return
  switchingScreen = true
  const view = screen.value
  try {
    if (document.fullscreenElement) return await document.exitFullscreen()
    if (!expanded.value && document.fullscreenEnabled && view.requestFullscreen) {
      try { return await view.requestFullscreen() } catch { /* Try the native window below. */ }
    }
    // Some WKWebViews lack element fullscreen. Preserve an already fullscreen window.
    const win = getCurrentWindow()
    if (expanded.value) {
      if (ownsFullscreen) await win.setFullscreen(false)
      ownsFullscreen = expanded.value = false
    } else {
      const alreadyFull = await win.isFullscreen()
      if (closed || view !== screen.value) return
      if (!alreadyFull) await win.setFullscreen(true)
      if (closed || view !== screen.value) {
        if (!alreadyFull) await win.setFullscreen(false)
        return
      }
      ownsFullscreen = !alreadyFull
      expanded.value = true
    }
    revealControls()
  } catch { error.value = '当前系统不支持全屏' }
  finally { switchingScreen = false }
}
function toggle() {
  if (!video.value) return
  if (video.value.paused) video.value.play().catch(()=>{})
  else video.value.pause()
}
function keydown(e) {
  if (e.code === 'Escape') {e.preventDefault();close();return}
  if (!current.value || ['INPUT','SELECT','BUTTON'].includes(e.target.tagName)) return
  if (e.code==='Space') {e.preventDefault();toggle()}
  if (e.code==='ArrowLeft' || e.code==='ArrowRight') video.value.currentTime += e.code==='ArrowLeft' ? -5 : 5
}
</script>

<template>
  <dialog class="vault" ref="box" aria-label="隐私库" :class="{ watching:current }" @cancel.prevent="close" @keydown.stop="keydown" @contextmenu.prevent>
    <div class="dialog-title">
      <h2><Icon name="lock" />隐私库</h2>
      <button title="锁定并关闭" @click="close"><Icon :name="unlocked ? 'lock' : 'close'" :size="17"/>{{ unlocked ? '立即锁定' : '' }}</button>
    </div>
    <form v-if="!unlocked" autocomplete="off" @submit.prevent="run('正在验证',unlock)">
      <div class="mark"><Icon name="shield" :size="36"/></div>
      <h3>{{ setup ? '设置隐私库密码' : '解锁隐私库' }}</h3>
      <p>{{ setup ? '密码只在本机使用，遗忘后无法找回视频。请使用独立的长密码。' : '验证后才能查看和播放。切换到其他窗口或离开播放器会锁定。' }}</p>
      <input ref="input" v-model="password" type="password" required minlength="10" maxlength="128" autocomplete="new-password" aria-label="隐私库密码" placeholder="密码，至少 10 个字符" />
      <input v-if="setup" v-model="repeat" type="password" required autocomplete="new-password" aria-label="再次输入密码" placeholder="再次输入密码" />
      <button type="submit" class="primary" :disabled="!!task || !available">{{ task || (setup ? '创建隐私库' : '解锁') }}</button>
    </form>
    <section v-else-if="current" ref="screen" class="private-screen" tabindex="0"
      :class="{ expanded, idle:controlsHidden }" @pointermove="revealControls" @pointerdown="revealControls"
      @keydown="revealControls" @fullscreenchange="screenChanged">
      <header>
        <button class="back" @click="back">‹ 返回隐私库</button>
        <strong>{{ current.title }}</strong>
        <small class="quality">{{ resolution }}{{ resolution ? ' · ' : '' }}{{ current.convertedSeconds != null ? '移入时已转码' : '移入时未转码' }}</small>
      </header>
      <div class="view" :class="{ reading:showText && rows.length }">
      <div class="picture">
        <video ref="video" playsinline disablepictureinpicture disableremoteplayback controlslist="nodownload noremoteplayback" @loadedmetadata="ready" @resize="updateResolution" @play="changePlaying(true)" @pause="changePlaying(false)" @timeupdate="tick" @ended="save()" @click="toggle" @error="current && video?.getAttribute('src') && (error = '视频读取失败，请检查文件完整性或系统解码支持。')" />
        <div class="sub" v-if="lines.length"><span v-for="line in lines" :key="line">{{ line }}</span></div>
      </div>
      <aside ref="transcriptList" v-if="showText && rows.length" aria-label="字幕全文">
        <button v-for="(row,i) in rows" :key="i" :class="{ active:i===activeLine }" @click="video.currentTime=row.start">
          <small>{{ clock(row.start) }}</small>{{ row.text }}
          <span v-if="row.zh && row.zh !== row.text">{{ row.zh }}</span>
        </button>
      </aside>
      </div>
      <div class="bar">
        <button :title="playing?'暂停':'播放'" @click="toggle"><Icon :name="playing?'pause':'play'"/></button>
        <small>{{ clock(time) }}</small>
        <input type="range" aria-label="隐私视频进度" :value="time" min="0" :max="duration || 0" step=".1" @input="video.currentTime=Number($event.target.value)" />
        <small>{{ clock(duration) }}</small>
        <select v-if="captions.length" v-model.number="choice" aria-label="选择字幕">
          <option v-for="(entry,i) in captions" :key="i" :value="i">{{ entry.name }}</option>
          <option :value="-1">关闭字幕</option>
        </select>
        <button v-if="rows.length" :aria-pressed="showText" @click="showText=!showText">全文 · {{ rows.length }} 句</button>
        <small v-if="!captions.length">暂无字幕</small>
        <button title="切换静音" @click="muted = video.muted = !muted"><Icon :name="muted ? 'muted' : 'volume'" /></button>
        <button title="切换全屏" @click="fullscreen"><Icon name="expand"/></button>
      </div>
    </section>
    <form v-else-if="manage" autocomplete="off" @submit.prevent="run('验证中',update)">
      <h3>{{ manage.restore ? '移回普通视频库' : manage.id ? '永久删除私密视频' : '修改隐私库密码' }}</h3>
      <p v-if="manage.restore" class="warning">《{{ manage.title }}》及字幕、译文将以明文保存在当前普通视频库，其他人可直接读取。校验成功后将删除加密副本。请保持窗口在前台。</p>
      <p v-else-if="manage.id">将删除《{{ manage.title }}》及所有加密记录，无法撤销。</p>
      <p v-else>需要验证原密码。新密码请单独保管，遗忘后无法找回。</p>
      <progress v-if="task && manage.restore" max="100" :value="progress" />
      <input v-model="password" type="password" aria-label="当前密码" placeholder="当前密码" autocomplete="off" required />
      <template v-if="!manage.id">
        <input v-model="nextPassword" type="password" aria-label="新密码" placeholder="新密码，至少 10 个字符" autocomplete="new-password" required minlength="10" maxlength="128"/>
        <input v-model="repeat" type="password" aria-label="确认新密码" placeholder="再次输入新密码" autocomplete="new-password" required />
      </template>
      <div class="bar">
        <button type="button" :disabled="!!task" @click="startManage(null)">取消</button>
        <button :disabled="!!task" :class="manage.id && !manage.restore?'danger':'primary'">{{ task || (manage.restore ? '确认移出' : manage.id ? '确认永久删除' : '更新密码') }}</button>
      </div>
    </form>
    <template v-else-if="selected">
      <h3>移入隐私库</h3>
      <p class="title">{{ selected.name }}</p>
      <p>视频、已有字幕、译文和播放进度会一起加密。隐私库只能查看字幕，若需要 AI 识别或翻译，请先在普通视频库完成。</p>
      <label v-if="!task" class="convert"><input type="checkbox" v-model="forceConvert" />重新编码为兼容 MP4（仅在播放异常时使用）</label>
      <template v-if="!task">
        <p v-if="forceConvert" class="warning">重新编码可能降低画质，校验后普通库原件将被移除。请先备份。</p>
        <p v-else>直接加密普通库中的文件，保留现有画质。校验通过后移除普通库中的视频和配套记录。</p>
        <div class="bar">
          <button @click="cancelSelection">取消</button>
          <button class="primary" @click="run('加密与校验',move)">{{ forceConvert ? '转码并移入' : '加密并移入' }}</button>
        </div>
      </template>
      <div v-else-if="conversionPrompt">
        <p role="alert">原画质试播失败或超时。重新编码可能降低画质，成功后会移除普通库原件。建议先取消并重试。</p>
        <div class="bar">
          <button class="primary" @click="answerConversion(false)">取消并保留原件</button>
          <button @click="answerConversion(true)">转码并移入</button>
        </div>
      </div>
      <div v-else role="status">
        <p>{{ task }}{{ progress ? ' · ' + progress + '%' : '…' }}</p>
        <progress :value="progress || undefined" max="100" />
        <p>请保持窗口在前台，锁定会中止处理。</p>
      </div>
    </template>
    <template v-else>
      <div class="bar"><span>{{ items.length }} 部视频</span><button class="primary" :disabled="!!task" @click="chooseFromLibrary"><Icon name="import" :size="16"/>从视频库移入</button></div>
      <p v-if="!items.length && !task">暂无私密视频。请在普通视频库中点击视频旁的锁形图标移入。</p>
      <div class="list">
        <div class="bar" v-for="item in items" :key="item.id">
          <button :disabled="!!task" @click="run('读取视频',()=>play(item))"><Icon name="play"/><span>{{ item.title }}</span><small>{{ item.position ? clock(item.position)+' · ' : '' }}{{ bytes(item.size) }}</small></button>
          <button title="移回普通视频库" :disabled="!!task" @click="startManage({...item, restore:true})">移出</button>
          <button title="删除私密视频" :disabled="!!task" @click="startManage(item)"><Icon name="trash" :size="17"/></button>
        </div>
      </div>
      <p>仅限本机解密播放。离开窗口或空闲 5 分钟后锁定。</p>
      <button class="back" :disabled="!!task" @click="startManage({})">修改密码</button>
    </template>
    <p v-if="error" role="alert">{{ error }}</p>
    <p v-if="note" role="status">{{ note }}</p>
  </dialog>
</template>

<style scoped>
.vault { width:min(480px,94vw); padding:24px 30px; max-height:90vh; overflow:auto; }
.convert { display:flex; align-items:center; gap:8px; margin-bottom:20px; font-size:13px; }
.convert input { accent-color:var(--accent); }
.vault::backdrop { backdrop-filter:blur(18px); background:#000a; }
h2,.bar,.mark,.list button { display:flex; align-items:center; gap:10px; }
h2 svg,.mark,.back { color:var(--accent); }
h3 { font-size:22px; margin:12px 0; }
.mark { justify-content:center; border-radius:24px; width:74px; height:74px; background:var(--tint); margin:24px auto; }
form { text-align:center; }
form input { width:100%; margin-bottom:12px; padding:14px; color:var(--text); background:var(--hover); border:1px solid var(--line); border-radius:12px; }
form button { width:100%; margin:8px 0 15px; }
.bar { justify-content:space-between; }
.bar input { flex:1; margin:0; accent-color:var(--accent); appearance:auto; }
.bar select { max-width:25%; background:var(--surface); }
.list { max-height:45vh; overflow:auto; margin-top:14px; }
.list button:first-child { flex:1; min-width:0; padding:14px 8px; }
.danger { background:#eb5258; color:white; font-weight:600; }
.list button span,.private-screen strong { flex:1; white-space:nowrap; overflow:hidden; text-overflow:ellipsis; text-align:left; }
.list small { color:var(--secondary); }
.vault.watching { width:96vw; height:96vh; max-height:96vh; padding:12px 16px; }
.vault.watching[open] { display:flex; flex-direction:column; }
.watching .dialog-title { margin:0; }
.private-screen { background:var(--surface); display:flex; flex-direction:column; flex:1; min-height:0; gap:8px; outline:none; }
.private-screen header { display:flex; align-items:center; gap:10px; }
.quality { color:var(--secondary); font-variant-numeric:tabular-nums; }
.view { display:grid; flex:1; min-height:0; grid-template-columns:minmax(0,1fr); grid-template-rows:minmax(0,1fr); }
.view.reading { grid-template-columns:minmax(0,1fr) minmax(190px,28%); gap:10px; }
.private-screen .bar { flex-wrap:wrap; }
aside { position:relative; overflow:auto; }
aside button { display:block; text-align:left; line-height:1.6; width:100%; overflow-wrap:anywhere; }
aside small,aside span { display:block; color:var(--secondary); }
aside button.active,[aria-pressed=true] { color:var(--accent); background:var(--tint); }
.picture { min-width:0; min-height:0; position:relative; display:grid; place-items:center; background:black; border-radius:12px; overflow:hidden; }
video { position:absolute; inset:0; width:100%; height:100%; object-fit:contain; cursor:pointer; }
.private-screen.expanded { position:fixed; inset:0; z-index:1; background:black; padding:0; }
.expanded .picture { border-radius:0; }
.expanded header, .expanded .bar { position:absolute; inset-inline:0; z-index:1; color:white; background:#080d13d9; padding:8px 16px; }
.expanded header { top:0; }
.expanded .bar { bottom:0; }
.expanded .quality { color:#ddd; }
.expanded:not(.idle) .sub { bottom:max(12%,78px); }
.expanded.idle header, .expanded.idle .bar { opacity:0; pointer-events:none; }
.expanded.idle video { cursor:none; }
.expanded aside { padding-block:64px 80px; }
.sub { position:absolute; justify-self:center; bottom:6%; max-width:94%; color:white; background:#000a; border-radius:8px; padding:5px 12px; text-align:center; font-size:clamp(16px,2vw,27px); pointer-events:none; }
.sub span { display:block; white-space:pre-line; }
[role=alert] { color:#fb847d; }
.title { color:var(--text); font-size:17px; }
</style>
