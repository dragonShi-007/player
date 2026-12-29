<script setup>
import { computed, onBeforeUnmount, onMounted, ref, shallowRef, watch } from 'vue'
import { Channel, invoke } from '@tauri-apps/api/core'
import { bytes } from './learning/media-format.js'
import Icon from './Icon.vue'

const props = defineProps({ busy: Boolean, destination: Object, tracks: Number })
const emit = defineEmits(['writing'])
const data = shallowRef(null)
const vault = computed(() => data.value?.private)
const scanning = ref(false), running = ref(false), progress = ref(null)
const error = ref(''), note = ref(''), action = ref('')
const password = ref(''), repeat = ref('')
const labels = { music: '音乐库', models: '本地模型', ollama: 'Ollama 数据' }
const title = item => item.kind === 'video' ? (item.index ? '其他视频目录' : '当前视频目录') : labels[item.kind]
const setup = computed(() => !vault.value?.exists)
const confirm = computed(() => action.value === 'reset' ? '确认迁回默认目录' :
  action.value === 'reconnect' ? '选择原隐私库' : setup.value ? '选择目录并创建' : '选择目录并迁移')

async function scan() {
  if (scanning.value) return
  scanning.value = true
  error.value = ''
  try { data.value = await invoke('library_storage') }
  catch (e) { error.value = e.message || String(e) }
  finally { scanning.value = false }
}
async function open(kind, index = null) {
  error.value = ''
  try { await invoke('open_library_folder', { kind, index }) }
  catch (e) { error.value = e.message || String(e) }
}
function clearPassword() {
  password.value = repeat.value = ''
}
function choose(value = '') {
  clearPassword()
  action.value = value
  note.value = error.value = ''
}
async function move() {
  if (running.value || props.busy) return
  if (setup.value && password.value !== repeat.value) {
    error.value = '两次输入的密码不一致'
    return
  }
  const previous = vault.value.path
  const channel = new Channel()
  channel.onmessage = n => { progress.value = n }
  running.value = true
  emit('writing', true)
  error.value = note.value = ''
  progress.value = null
  try {
    const operation = invoke('vault_relocate', {
      password: password.value, setup: setup.value, action: action.value, progress: channel
    })
    clearPassword()
    const clean = await operation
    if (clean == null) return
    note.value = !clean ? '已切换到新库，旧库可能仍有密文，请核对新库后检查原目录 ' + previous :
      action.value === 'reconnect' ? '已重新连接隐私库' : setup.value ? '隐私库已创建' : '已校验并迁移全部加密文件'
    action.value = ''
    await scan()
  } catch (e) { error.value = e.message || String(e) }
  finally {
    clearPassword()
    running.value = false
    emit('writing', false)
  }
}
onMounted(() => {
  window.addEventListener('blur', clearPassword)
  scan()
})
onBeforeUnmount(() => {
  window.removeEventListener('blur', clearPassword)
  clearPassword()
})
watch(() => props.destination?.path, () => { if (!running.value && !action.value) scan() })
</script>

<template>
  <section aria-label="磁盘占用" class="storage">
    <header>
      <strong>磁盘占用</strong>
      <button :disabled="scanning || busy || !!action" @click="scan">{{ scanning ? '统计中…' : '刷新占用' }}</button>
    </header>
    <article v-if="vault && !vault.error">
      <header>
        <strong><Icon name="lock" :size="16" />隐私库</strong>
        <span>{{ !vault.online ? '未连接' : setup ? '未创建' : bytes(vault.bytes) }}</span>
      </header>
      <small class="path">{{ vault.path }}</small>
      <small v-if="!vault.online">请接入原硬盘后刷新。盘符或挂载位置改变时，可选择包含 key 的原隐私库文件夹。</small>
      <div v-if="!action" class="buttons">
        <button v-if="vault.online && vault.exists" :disabled="busy" @click="open('private')">打开加密目录</button>
        <button v-if="vault.online && vault.custom" :disabled="busy" @click="choose('reset')">迁回默认目录</button>
        <button class="accent" :disabled="busy || scanning" @click="choose(vault.online ? 'move' : 'reconnect')">
          {{ !vault.online ? '重新定位' : setup ? '自定义目录并创建' : '更改目录并迁移' }}
        </button>
      </div>
      <form v-else-if="!running" @submit.prevent="move" autocomplete="off">
        <small v-if="action === 'reconnect'">将核对原库标识和密码，仅更新位置。</small>
        <template v-else>
          <small v-if="action === 'move'">可选择本机或外接硬盘上的文件夹，将在其中新建 DaoWave Private。</small>
          <small v-if="setup">请设置独立密码并妥善保管，遗忘后无法找回。</small>
          <small v-else>整库复制密钥、视频、字幕和进度。校验并切换成功后删除旧库密文。请确保目标空间足够，期间不要断开硬盘。</small>
        </template>
        <input type="password" v-model="password" :placeholder="setup ? '设置密码，至少 10 个字符' : '输入隐私库密码'" aria-label="隐私库密码" minlength="10" maxlength="128" required autocomplete="new-password"/>
        <input v-if="setup" type="password" v-model="repeat" aria-label="再次输入密码" placeholder="再次输入密码" required autocomplete="new-password"/>
        <div class="buttons">
          <button type="button" @click="choose()">取消</button>
          <button type="submit" class="accent" :disabled="busy">{{ confirm }}</button>
        </div>
      </form>
      <div v-else role="status">
        <small>{{ progress == null ? '等待选择或验证…' : progress === 0 ? '正在验证密码和检查目录…' : '正在复制并校验密文 · ' + progress + '%' }} 请勿退出应用或断开硬盘。</small>
        <progress max="100" :value="progress || undefined" />
      </div>
    </article>
    <p v-if="error || vault?.error" role="alert">{{ error || vault.error }}</p>
    <p v-if="note" role="status">{{ note }}</p>
    <div class="folder" v-for="item in data?.folders" :key="item.path">
      <div>
        <strong>{{ title(item) }}<template v-if="item.kind === 'music'"> · {{ tracks }} 首</template></strong>
        <small class="path" :title="item.path">{{ item.path }}</small>
      </div>
      <span>{{ item.bytes == null ? '不可用' : bytes(item.bytes) }}</span>
      <button :disabled="busy || item.bytes == null" :aria-label="'打开' + title(item)" @click="open(item.kind, item.index)">打开目录</button>
    </div>
    <small>按各目录内的文件大小统计，不含仅引用的外部歌曲和模型。</small>
  </section>
</template>

<style scoped>
.storage { margin-bottom:16px; }
header,.buttons,.folder,strong { display:flex; align-items:center; gap:8px; }
header { justify-content:space-between; }
strong,span,button { font-size:13px; }
span { font-variant-numeric:tabular-nums; white-space:nowrap; color:var(--secondary); }
button { padding:7px 9px; color:var(--accent); }
article { margin:8px 0; padding:14px; border-radius:12px; background:var(--hover); }
article .path,p { overflow-wrap:anywhere; }
.buttons { justify-content:flex-end; flex-wrap:wrap; margin-top:10px; }
.accent { background:var(--tint); font-weight:600; }
input { margin-top:10px; padding:10px; width:100%; border:1px solid var(--line); border-radius:9px; background:var(--surface); color:var(--text); }
.folder { padding:10px 0; border-bottom:1px solid var(--line); }
.folder div { flex:1; min-width:0; }
.folder .path { overflow:hidden; text-overflow:ellipsis; white-space:nowrap; }
progress { width:100%; accent-color:var(--accent); }
p { font-size:13px; color:var(--accent); }
p[role=alert] { color:var(--text); }
@media(max-width:520px) { .folder { flex-wrap:wrap; justify-content:space-between; } .folder div { flex-basis:100%; } }
</style>
