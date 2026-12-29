<script setup>
import { computed, nextTick, onMounted, onBeforeUnmount, ref, shallowRef } from 'vue'
import { Channel, convertFileSrc, invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import dialogPolyfill from 'dialog-polyfill'
import { bytes, clock } from './learning/media-format.js'
import { privateRecords, privateCaptions, privateLines } from './learning/private-media.js'
import Icon from './Icon.vue'

const props = defineProps({ source: Object, available: Function, moved: Function, notice: Function })
const emit = defineEmits(['close'])
const box = ref(null), screen = ref(null), video = ref(null), input = ref(null)
const available = ref(false)
const setup = ref(false), unlocked = ref(false), password = ref(''), repeat = ref('')
const error = ref(''), note = ref(''), task = ref(''), progress = ref(0)
const manage = shallowRef(null), nextPassword = ref(''), muted = ref(false)
const selected = shallowRef(props.source), items = shallowRef([]), current = shallowRef(null)
const captions = shallowRef([]), choice = ref(0), playing = ref(false), time = ref(0), duration = ref(0)
const lines = computed(() => privateLines(captions.value[choice.value], time.value))
let ticket = '', closed = false, stop, probe, lastSave = 0
const access = (command, params = {}) => invoke(command, { ...params, ticket })
function discard(element) {
  if (!element) return
  element.pause()
  element.removeAttribute('src')
  element.load()
}
function close() {
  if (closed) return
  closed = true
  discard(video.value)
  probe?.cancel()
  ticket = password.value = repeat.value = nextPassword.value = ''
  manage.value = null
  items.value = captions.value = []
  current.value = selected.value = null
  if (stop) void Promise.resolve(stop()).catch(() => {})
  void invoke('vault_lock').catch(() => {})
  void invoke('playback_load', { playing:false }).catch(() => {})
  box.value?.close()
  emit('close')
}
function blur() {
  if (task.value !== '选择文件') close()
}
function hide() {
  if (document.hidden && task.value !== '选择文件') close()
}
onMounted(async () => {
  if (!box.value.showModal) {
    box.value.classList.add('dialog-fallback')
    dialogPolyfill.registerDialog(box.value)
  }
  box.value.showModal()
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
async function pick() {
  const name = await access('vault_pick')
  if (document.hidden) return close()
  if (name && !closed) selected.value = { name }
}
function testPlayback(route) {
  return new Promise((resolve,reject) => {
    const element = document.createElement('video')
    const timer = setTimeout(() => finish(false), 30000)
    function finish(ok) {
      clearTimeout(timer)
      element.onloadeddata = element.onerror = null
      discard(element)
      probe = null
      if (ok) resolve()
      else reject(Error('无法直接播放这个视频，移入已取消，原文件保留。'))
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
  const { edits, forget } = privateRecords(item.id ? item : null)
  const channel = new Channel(n => { progress.value = n })
  let route
  try {
    route = await access('vault_stage', { library:item.id || null, preferences:edits, progress:channel })
    if (closed) return
    task.value = '验证播放'
    await testPlayback(route)
    if (closed) return
    task.value = '移入隐私库'
    const removed = await access('vault_finish', { route, commit:true, progress:new Channel(n => { progress.value = n }) })
    route = null
    props.moved(item)
    if (removed && item.id) {
      try { forget() } catch { props.notice('已加密移入，本机旧校对记录清理失败。') }
    }
    if (!removed) {
      const text = '加密副本已保存，但原文件或配套数据未完全移除，请检查源目录。'
      if (closed) props.notice(text)
      else error.value = text
    } else note.value = '已移入隐私库'
    if (!closed) await load()
  } catch (err) {
    if (route && !closed) await access('vault_finish',{route,commit:false,progress:new Channel()}).catch(()=>{})
    if (closed && task.value === '移入隐私库') props.notice('移入未完成，请检查源目录。')
    throw err
  } finally {
    selected.value = null
    progress.value = 0
  }
}
function changePlaying(value) {
  playing.value = value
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
  current.value = { id:item.id, title:item.title, position:data.position, route:data.route }
  await nextTick()
  if (closed) return
  video.value.src = convertFileSrc(data.route,'vault')
  video.value.load()
  screen.value.focus()
}
function ready() {
  const el = video.value
  if (!current.value || !el) return
  duration.value = el.duration
  if (current.value.position > 0 && current.value.position < el.duration) el.currentTime = current.value.position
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
  current.value = null
  captions.value = []
  changePlaying(false)
  discard(video.value)
}
async function fullscreen() {
  try {
    if (document.fullscreenElement) await document.exitFullscreen()
    else await screen.value.requestFullscreen()
  } catch { error.value = '当前系统不支持全屏' }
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
    <section v-else-if="current" ref="screen" class="private-screen" tabindex="0">
      <button class="back" @click="back">‹ 返回隐私库</button>
      <strong>{{ current.title }}</strong>
      <div class="picture">
        <video ref="video" playsinline disablepictureinpicture disableremoteplayback controlslist="nodownload noremoteplayback" @loadedmetadata="ready" @play="changePlaying(true)" @pause="changePlaying(false)" @timeupdate="tick" @ended="save()" @click="toggle" @error="current && video?.getAttribute('src') && (error = '视频读取失败，请检查文件完整性或系统解码支持。')" />
        <div class="sub" v-if="lines.length"><span v-for="line in lines" :key="line">{{ line }}</span></div>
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
        <button title="切换静音" @click="muted = video.muted = !muted"><Icon :name="muted ? 'muted' : 'volume'" /></button>
        <button title="切换全屏" @click="fullscreen"><Icon name="expand"/></button>
      </div>
    </section>
    <form v-else-if="manage" autocomplete="off" @submit.prevent="run('验证中',update)">
      <h3>{{ manage.id ? '永久删除私密视频' : '修改隐私库密码' }}</h3>
      <p v-if="manage.id">将删除《{{ manage.title }}》及所有加密记录，无法撤销。</p>
      <p v-else>需要验证原密码。新密码请单独保管，遗忘后无法找回。</p>
      <input v-model="password" type="password" aria-label="当前密码" placeholder="当前密码" autocomplete="off" required />
      <template v-if="!manage.id">
        <input v-model="nextPassword" type="password" aria-label="新密码" placeholder="新密码，至少 10 个字符" autocomplete="new-password" required minlength="10" maxlength="128"/>
        <input v-model="repeat" type="password" aria-label="确认新密码" placeholder="再次输入新密码" autocomplete="new-password" required />
      </template>
      <div class="bar">
        <button type="button" :disabled="!!task" @click="startManage(null)">取消</button>
        <button :disabled="!!task" :class="manage.id?'danger':'primary'">{{ task || (manage.id ? '确认永久删除' : '更新密码') }}</button>
      </div>
    </form>
    <template v-else-if="selected">
      <h3>移入隐私库</h3>
      <p class="title">{{ selected.name }}</p>
      <p>将加密并试播。成功后会删除原视频{{ selected.id ? '及库内明文字幕和播放记录' : '' }}。已有备份、系统缩略图和其他副本需单独处理。</p>
      <div class="bar" v-if="!task">
        <button @click="selected=null">取消</button><button class="primary" @click="run('加密与校验',move)">加密并移入</button>
      </div>
      <div v-else><p>{{ task }} · {{ progress }}%</p><progress :value="progress" max="100" /></div>
    </template>
    <template v-else-if="task === '选择文件'"><p>正在选择视频…</p></template>
    <template v-else>
      <div class="bar"><span>{{ items.length }} 部视频</span><button class="primary" :disabled="!!task" @click="run('选择文件',pick)"><Icon name="import" :size="16"/>从电脑移入</button></div>
      <p v-if="!items.length && !task">暂无私密视频。可直接移入本机能播放的视频，或在视频库中点击锁形图标。</p>
      <div class="list">
        <div class="bar" v-for="item in items" :key="item.id">
          <button :disabled="!!task" @click="run('读取视频',()=>play(item))"><Icon name="play"/><span>{{ item.title }}</span><small>{{ item.position ? clock(item.position)+' · ' : '' }}{{ bytes(item.size) }}</small></button>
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
.vault.watching { width:min(95vw,1280px); max-height:96vh; padding:14px 20px; }
.private-screen { background:var(--surface); display:grid; grid-template-columns:auto 1fr; gap:8px; align-items:center; outline:none; }
.private-screen:fullscreen { grid-template-rows:auto minmax(0,1fr) auto; padding:12px; }
.private-screen .bar,.picture { grid-column:1/-1; }
.picture { min-height:0; position:relative; display:grid; place-items:center; background:black; border-radius:12px; overflow:hidden; }
video { width:100%; height:calc(94vh - 200px); object-fit:contain; cursor:pointer; }
:fullscreen video { height:calc(100vh - 130px); }
.sub { position:absolute; bottom:6%; max-width:94%; color:white; background:#000a; border-radius:8px; padding:5px 12px; text-align:center; font-size:clamp(16px,2vw,27px); pointer-events:none; }
.sub span { display:block; white-space:pre-line; }
[role=alert] { color:#fb847d; }
.title { color:var(--text); font-size:17px; }
</style>
