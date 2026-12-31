<script setup>
import { computed, provide, watch, onMounted, onBeforeUnmount, ref, shallowRef } from 'vue'
import { Channel, convertFileSrc, invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { bytes, clock } from './learning/media-format.js'
import { preparePrivateVideo, restorePrivateRecords, privateRecords, privateCaptions } from './learning/private-media.js'
import { enginePreference, verifyNative } from './learning/native-video.js'
import { directMkv, playMkv } from './learning/mkv-playback.js'
import { VideoLearningView } from './learning/video-learning-view.js'
import { positionTracker } from './learning/playback-position.js'
import Icon from './Icon.vue'
import Player from './Player.vue'
import VideoPoster from './VideoPoster.vue'
import { posterKey, posterQueue } from './learning/video-posters.js'

const props = defineProps({ source: Object, available: Function, moved: Function, notice: Function })
const emit = defineEmits(['close', 'library', 'restored', 'watching'])
const box = ref(null), player = ref(null), input = ref(null)
const available = ref(false)
const setup = ref(false), unlocked = ref(false), password = ref(''), repeat = ref('')
const error = ref(''), note = ref(''), task = ref(''), progress = ref(0)
const manage = shallowRef(null), nextPassword = ref('')
const selected = shallowRef(props.source), items = shallowRef([]), current = shallowRef(null)
watch(current, value => emit('watching', !!value), { flush:'sync' })
function chooseFromLibrary() {
  close()
  emit('library')
}
const captions = shallowRef([]), choice = ref(0), showText = ref(false), transcriptList = ref(null)
const transcript = computed(() => captions.value[choice.value]?.data)
watch([transcriptList, transcript, player], ([host, data, instance], _, onCleanup) => {
  if (!host || !data || !instance?.video) return
  const view = new VideoLearningView({ video:instance.video, service:{ transcript:() => data, readOnly:true } })
  host.append(view.dom)
  onCleanup(() => view.destroy())
}, { flush:'post' })
let ticket = '', closed = false, stop, probe
const access = (command, params = {}) => invoke(command, { ...params, ticket })
// Isolate private previews from ordinary library requests and caches.
const posters = posterQueue(id => closed ? null : access('vault_poster', { id }), 12)
provide(posterKey, posters)
function discard(element) {
  if (!element) return
  element.pause()
  element.removeAttribute('src')
  element.load()
}
function releasePlayback() {
  // Detach the private stream immediately, before Vue unmounts the shared player.
  player.value?.release()
  current.value = null
  // Release the decoded tracks as well as Vue's active line and list.
  for (const track of captions.value) {
    track.name = ''
    track.data.segments.length = 0
  }
  showText.value = false
  captions.value = []
  choice.value = 0
}
function close() {
  if (closed) return
  closed = true
  posters.clear()
  void invoke('vault_lock').catch(() => {})
  releasePlayback()
  probe?.cancel()
  ticket = password.value = repeat.value = nextPassword.value = ''
  manage.value = null
  items.value = []
  error.value = note.value = ''
  for (const field of box.value?.querySelectorAll('input[type=password]') || []) field.value = ''
  selected.value = null
  if (stop) void Promise.resolve(stop()).catch(() => {})
  void invoke('playback_load', { playing:false }).catch(() => {})
  emit('close')
}
// Sleep only affects playback. Leave imports, restores and password changes alone.
function stopForSleep() {
  if (current.value) close()
}
defineExpose({ stopForSleep, close })
function blur() {
  close()
}
function hide() {
  if (document.hidden) close()
}
onMounted(async () => {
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
    posters.clear()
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
  posters.clear()
  await load()
  note.value = deleting ? '已永久删除' : '密码已更新'
}
const nativeCall = (command, args) => access('vault_' + command, args)
async function testPlayback(route, item) {
  if (enginePreference() === 'mpv') {
    try {
      await verifyNative(route,item.track || 0,nativeCall)
      return !closed
    } catch { if (closed) return false }
  }
  return new Promise(resolve => {
    const element = document.createElement('video')
    const timer = setTimeout(() => finish(false), 30000)
    let dispose
    function finish(ok) {
      dispose?.()
      clearTimeout(timer)
      element.onloadeddata = element.onerror = null
      discard(element)
      element.remove()
      probe = null
      resolve(ok)
    }
    probe = { cancel: () => finish(false) }
    element.muted = true
    element.preload = 'auto'
    element.playsInline = true
    element.onloadeddata = () => finish(element.videoWidth > 0 && element.videoHeight > 0)
    element.onerror = () => finish(false)
    if (directMkv(item)) {
      // WebKit may defer decoding a detached element. Never expose controls
      // or allow the private verification frame to leave the app.
      element.style.cssText = 'position:fixed;width:1px;height:1px;opacity:0;pointer-events:none'
      element.setAttribute('aria-hidden', 'true')
      element.setAttribute('x-webkit-airplay', 'deny')
      element.disableRemotePlayback = element.disablePictureInPicture = true
      document.body.append(element)
      dispose = playMkv(element, {
        session:route, size:item.mediaBytes, track:item.track, privateVideo:true, onError:() => finish(false)
      })
      return
    }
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
      locked:() => closed,
      stage() {
        progress.value = 0
        task.value = '加密视频'
        return access('vault_stage', { library:item.id, preferences:edits, progress:channel() })
      },
      playable(route) {
        task.value = '验证播放'
        return testPlayback(route, item)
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
    selected.value = null
    progress.value = 0
  }
}
function changePlaying(playing) {
  void invoke('playback_load', { playing }).catch(() => {})
}
async function play(item) {
  const { route, position, convertedSeconds, records, track, mkv, mediaBytes } = await access('vault_play',{id:item.id})
  if (closed) return
  captions.value = privateCaptions(records, track)
  choice.value = 0
  current.value = {
    id:item.id, title:item.title, route, position, convertedSeconds,
    session:{
      route, track, mkv, mediaBytes, nativeCall, url:convertFileSrc(route, 'vault'),
      duration:convertedSeconds,
      position:positionTracker(() => position, time => save(route, time))
    }
  }
}
function save(route, time, final = false) {
  if (closed || route !== current.value?.route) return
  void access('vault_position', { route, time, close:final })
    .catch(() => { if (!closed) error.value = '未能保存加密进度' })
}
function back() {
  const old = current.value
  if (!old) return
  const video = player.value?.video
  const time = video?.ended ? 0 : (video?.readyState >= 1 ? video.currentTime : old.position)
  save(old.route, time, true)
  items.value = items.value.map(item => item.id === old.id ? { ...item, position:time } : item)
  releasePlayback()
  changePlaying(false)
}
function keydown(event) {
  if (event.code === 'Escape' && !event.defaultPrevented) {
    event.preventDefault()
    close()
  }
}
</script>

<template>
  <section class="vault" ref="box" aria-label="隐私库" :class="{ watching:current, locked:!unlocked }" @keydown.stop="keydown" @contextmenu.prevent>
    <div v-if="!current" class="dialog-title">
      <h2>隐私库</h2>
      <button v-if="unlocked" title="锁定并关闭" @click="close"><Icon name="lock" :size="17"/>立即锁定</button>
    </div>
    <form v-if="!unlocked" autocomplete="off" @submit.prevent="run('正在验证',unlock)">
      <div class="mark"><Icon name="shield" :size="36"/></div>
      <h3>{{ setup ? '设置隐私库密码' : '解锁隐私库' }}</h3>
      <p>{{ setup ? '密码只在本机使用，遗忘后无法找回视频。请使用独立的长密码。' : '验证后才能查看和播放。切换到其他窗口或离开播放器会锁定。' }}</p>
      <input ref="input" v-model="password" type="password" required minlength="10" maxlength="128" autocomplete="new-password" aria-label="隐私库密码" placeholder="密码，至少 10 个字符" />
      <input v-if="setup" v-model="repeat" type="password" required autocomplete="new-password" aria-label="再次输入密码" placeholder="再次输入密码" />
      <button type="submit" class="primary" :disabled="!!task || !available">{{ task || (setup ? '创建隐私库' : '解锁') }}</button>
    </form>
    <Player v-else-if="current" ref="player" :key="current.id" :private-session="current.session"
      :transcript="transcript" @playing="changePlaying" @message="error = $event">
      <template #header="{ resolution }">
        <button class="back" @click="back">‹ 返回隐私库</button>
        <strong>{{ current.title }}</strong>
        <small class="quality">{{ resolution }}<template v-if="current.convertedSeconds != null"> · 旧版移入时已转码</template></small>
        <select v-if="captions.length" v-model.number="choice" aria-label="选择字幕">
          <option v-for="(entry,i) in captions" :key="i" :value="i">{{ entry.name }}</option>
        </select>
        <button v-if="transcript" :aria-pressed="showText" @click="showText=!showText">全文 · {{ transcript.segments.length }} 句</button>
        <small v-else>暂无字幕</small>
        <button title="立即锁定" aria-label="立即锁定" @click="close"><Icon name="lock" :size="17"/></button>
      </template>
      <template #panel>
        <aside v-if="showText && transcript" ref="transcriptList" class="sidebar" aria-label="字幕全文" />
      </template>
    </Player>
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
    <section v-else-if="selected" class="transfer">
      <h3>移入隐私库</h3>
      <p class="title">{{ selected.name }}</p>
      <p>视频、已有字幕、译文和播放进度会一起加密。隐私库只能查看字幕，若需要 AI 识别或翻译，请先在普通视频库完成。</p>
      <template v-if="!task">
        <p>直接加密普通库中的文件，保留现有画质。校验通过后移除普通库中的视频和配套记录。</p>
        <div class="bar">
          <button @click="selected = null">取消</button>
          <button class="primary" @click="run('加密与校验',move)">加密并移入</button>
        </div>
      </template>
      <div v-else role="status">
        <p>{{ task }}{{ progress ? ' · ' + progress + '%' : '…' }}</p>
        <progress :value="progress || undefined" max="100" />
        <p>请保持窗口在前台，锁定会中止处理。</p>
      </div>
    </section>
    <template v-else>
      <div class="bar"><span>{{ items.length }} 部视频</span><button class="primary" :disabled="!!task" @click="chooseFromLibrary"><Icon name="import" :size="16"/>从视频库移入</button></div>
      <p v-if="!items.length && !task">暂无私密视频。请在普通视频库中点击视频旁的锁形图标移入。</p>
      <div class="list">
        <article v-for="item in items" :key="item.id" class="private-row">
          <button class="watch" :disabled="!!task" :title="item.title" @click="run('读取视频',()=>play(item))">
            <span class="private-art">
              <VideoPoster v-if="item.hasPoster" :item="item"/>
              <Icon v-else name="lock" :size="32"/>
              <small v-if="item.position">已看 {{ clock(item.position) }}</small>
            </span>
            <strong>{{ item.title }}</strong>
          </button>
          <div class="bar">
            <small>{{ bytes(item.size) }}</small>
            <button title="移回普通视频库" :disabled="!!task" @click="startManage({...item, restore:true})">移出</button>
            <button title="删除私密视频" :disabled="!!task" @click="startManage(item)"><Icon name="trash" :size="17"/></button>
          </div>
        </article>
      </div>
      <p>仅限本机解密播放。离开窗口或空闲 5 分钟后锁定。</p>
      <button class="back" :disabled="!!task" @click="startManage({})">修改密码</button>
    </template>
    <p v-if="error" role="alert">{{ error }}</p>
    <p v-if="note" role="status">{{ note }}</p>
  </section>
</template>

<style scoped>
.vault { width:100%; min-height:65vh; }
.vault.locked { background:radial-gradient(ellipse 50% 65% at 50% 45%,var(--tint),transparent); }
.vault p { margin:16px 0; color:var(--secondary); overflow-wrap:anywhere; line-height:1.8; }
.vault .dialog-title { margin-bottom:28px; }
.vault .dialog-title button { border:1px solid var(--line); border-radius:22px; padding:10px 18px; }
form,.transfer { width:min(100%,450px); margin:7vh auto 0; }
.locked form { width:min(100%,380px); }
.private-row { min-width:0; }
.private-art { width:100%; aspect-ratio:16/9; display:grid; place-items:center; position:relative; overflow:hidden; color:#70f3d4; border-radius:15px; background:radial-gradient(ellipse at 30% 0%,#23515a,transparent 75%),linear-gradient(120deg,#122a30,#272639); }
.private-art .video-poster { position:absolute; inset:0; }
.private-art small { position:absolute; bottom:10px; right:10px; border-radius:6px; background:#090b12bd; color:white; padding:3px 7px; }
.private-row .watch { display:block; width:100%; padding:0; text-align:left; }
.private-row .watch:hover { color:var(--accent); background:none; }
.private-row strong { font-size:16px; display:block; white-space:nowrap; overflow:hidden; text-overflow:ellipsis; margin:12px 2px 0; }
.private-row .bar { font-size:13px; gap:0; color:var(--secondary); }
.private-row .bar small { flex:1; padding-left:2px; font-size:12px; }
.vault:not(.watching)>[role=alert],.vault>[role=status] { text-align:center; }
.vault>[role=alert] { color:#fb847d; }
.vault p.title { color:var(--text); }
h2,.bar,.mark,.list button { display:flex; align-items:center; gap:10px; }
h2 svg,.mark,.back { color:var(--accent); }
h3 { font-size:22px; margin:12px 0; }
.mark { justify-content:center; border-radius:24px; width:74px; height:74px; background:var(--tint); margin:24px auto; }
form { text-align:center; }
form input { width:100%; margin-bottom:12px; padding:14px; color:var(--text); background:var(--hover); border:1px solid var(--line); border-radius:12px; }
form button { width:100%; margin:8px 0 15px; }
.bar { justify-content:space-between; }
.list { display:grid; grid-template-columns:repeat(auto-fill,minmax(min(100%,clamp(232px,20vw,280px)),1fr)); gap:22px 20px; margin-top:24px; }
.danger { background:#eb5258; color:white; font-weight:600; }
.watching strong { flex:1; white-space:nowrap; overflow:hidden; text-overflow:ellipsis; text-align:left; }

.vault.watching { height:100vh; height:100dvh; padding:12px 16px; display:flex; flex-direction:column; }
.watching .player { flex:1; }
.watching select { width:auto; max-width:25%; }
.quality { color:#b7bdc8; font-variant-numeric:tabular-nums; }
.watching .sidebar { flex:none; width:clamp(260px,31vw,490px); min-height:0; color:var(--text); border-radius:0; }
.watching [aria-pressed=true] { color:var(--accent); background:var(--tint); }
@media (max-width:720px) {
  .quality { display:none; }
  .watching .sidebar { width:100%; height:40%; }
}
[role=alert] { color:#fb847d; }
.title { color:var(--text); font-size:17px; }
</style>
