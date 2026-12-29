<script setup>
import { computed, onBeforeUnmount, onMounted, ref, shallowRef } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { ask } from '@tauri-apps/plugin-dialog'
import { defaults, prepareProfile, roles, speechModels } from './learning/ai-services.js'

const emit = defineEmits(['writing'])
const saved = shallowRef(null), active = ref(0), routes = ref([]), profiles = ref([])
const keys = ref(['', '', '', '']), busy = ref(false), error = ref(''), status = ref('')
const profile = computed(() => profiles.value[active.value])
const stored = computed(() => saved.value?.profiles[active.value])
const speech = computed(() => profile.value?.kind === 'speech')
const bailian = computed(() => profile.value?.provider === 'bailian')
function clearKeys() { keys.value.fill('') }
function load(data) {
  saved.value = data
  routes.value = [...data.routes]
  profiles.value = data.profiles.map(e => e && {
    ...e.profile, languages: e.profile.hints.join(', '),
    hotwords: Object.keys(e.profile.vocabulary).length ? JSON.stringify(e.profile.vocabulary) : ''
  })
  clearKeys()
}
function change(kind, provider = 'bailian') {
  const i = active.value
  const old = profiles.value[i]
  if (kind !== old?.kind) routes.value = routes.value.map(slot => slot === i ? null : slot)
  keys.value[i] = ''
  profiles.value[i] = kind ? { ...defaults(kind, provider), name: old?.name || '模型 ' + (i + 1), languages: '', hotwords: '' } : null
  status.value = error.value = ''
}
function draft() {
  return { profiles: profiles.value.map(prepareProfile), version: saved.value.version, routes: [...routes.value] }
}
async function run(fn) {
  if (busy.value) return
  busy.value = true
  emit('writing', true)
  error.value = status.value = ''
  try { await fn() } catch (e) { error.value = e.message || String(e) }
  finally { busy.value = false; emit('writing', false) }
}
async function save() {
  const result = await invoke('save_ai_settings', { draft: draft(), keys: [...keys.value] })
  load(result)
  status.value = result.warning || '已保存模型和默认选择'
}
async function test() {
  const i = active.value
  if (keys.value[i] || JSON.stringify(prepareProfile(profile.value, i)) !== JSON.stringify(stored.value.profile)) throw Error('请先保存模型配置')
  if (!await ask('会向所选服务发送' + (speech.value ? '一秒静音' : '一句测试文字') + '及配置的提示，可能产生费用。', { title:'测试已保存模型', okLabel:'发送测试', cancelLabel:'取消' })) return
  const start = Date.now()
  await invoke('test_ai_service', { slot: i, id: stored.value.id })
  status.value = '服务已响应 · ' + (Date.now() - start) + ' ms'
}
onMounted(async () => {
  try { load(await invoke('ai_settings')) } catch (e) { error.value = e.message || String(e) }
})
onBeforeUnmount(clearKeys)
</script>

<template>
  <section class="services">
    <div class="banner">
      <header>
        <b>外部模型</b>
        <button v-if="saved" class="accent" :disabled="busy" @click="run(save)">保存全部</button>
      </header>
      <p v-if="error" role="alert">{{ error }}</p>
      <p v-else-if="status" role="status">{{ status }}</p>
    </div>
    <fieldset v-if="saved" :disabled="busy">
      <small>可配置四个模型，按用途选择，也可共用。留在本地的任务沿用「本地 AI」设置。</small>
      <div class="grid routes">
        <label v-for="(role, i) in roles" :key="role">{{ role }}
          <select v-model="routes[i]" :aria-label="role">
            <option :value="null">本地 AI</option>
            <template v-for="(p, j) of profiles" :key="j">
              <option v-if="p?.kind === (i < 2 ? 'speech' : 'translation')" :value="j">{{ j + 1 }} · {{ p.name }}</option>
            </template>
          </select>
        </label>
      </div>
      <div class="slots">
        <button v-for="(p,i) in profiles" :key="i" :aria-pressed="i === active" @click="active=i; error=status=''">
          <span>{{ i+1 }} · {{ p?.name || '未配置' }}</span>
          <small>{{ !p ? '添加模型' : p.kind === 'speech' ? '语音识别' : '文本翻译' }}</small>
        </button>
      </div>
      <div v-if="!profile" class="empty">
        <b>配置模型 {{ active + 1 }}</b>
        <div><button class="accent" @click="change('speech')">添加语音识别</button>
        <button class="accent" @click="change('translation')">添加文本翻译</button></div>
      </div>
      <template v-else>
        <div class="grid">
          <label>模型名称<input v-model.trim="profile.name" maxlength="60" /></label>
          <label>用途<select :value="profile.kind" @change="change($event.target.value, profile.provider)">
            <option value="speech">语音识别</option><option value="translation">文本翻译</option>
          </select></label>
          <label>提供商<select :value="profile.provider" @change="change(profile.kind, $event.target.value)">
            <option value="bailian">阿里云百炼</option><option value="openai">OpenAI 兼容</option>
          </select></label>
          <label>模型 ID<select v-if="speech && bailian" v-model="profile.model" @change="profile.speakers=profile.dialect=false">
            <option v-for="id in speechModels" :key="id">{{ id }}</option>
          </select><input v-else v-model.trim="profile.model" placeholder="输入模型 ID" /></label>
          <template v-if="bailian">
            <label>地域<select v-model="profile.region"><option value="cn-beijing">北京</option><option value="ap-southeast-1">新加坡</option></select></label>
            <label>业务空间 ID<input v-model.trim="profile.workspace" placeholder="WorkspaceId" autocomplete="off"/></label>
          </template>
          <label v-else class="wide">Base URL<input v-model.trim="profile.base" placeholder="https://api.openai.com/v1"/></label>
          <label>API Key<input :key="active" type="password" v-model="keys[active]" autocomplete="new-password"
            :placeholder="stored?.keySet ? '已保存，留空保留' : bailian ? '与地域对应的密钥' : '无鉴权服务可留空'" /></label>
          <label>超时（秒）<input v-model.number="profile.timeout" type="number" min="5" max="600" /></label>
        </div>
        <small v-if="bailian">按业务空间和地域生成地址。请使用对应地域的 API Key。</small>
        <small v-else>{{ speech ? '要求支持 /audio/transcriptions、verbose_json 与时间戳。' : '自动追加 /chat/completions。' }}仅本机回环地址可用 HTTP。</small>
        <details :key="active">
          <summary>{{ speech ? '识别参数与热词' : '翻译参数与提示词' }}</summary>
          <div class="grid">
            <template v-if="speech">
              <template v-if="bailian">
                <template v-if="profile.model === speechModels[0]">
                  <label class="check">说话人分离<input type="checkbox" v-model="profile.speakers" @change="profile.dialect=false; profile.languages=''"/></label>
                  <label class="check">保留方言<input type="checkbox" :disabled="profile.speakers" v-model="profile.dialect" /></label>
                </template>
                <label>语言提示（最多四种）<input :disabled="profile.speakers" v-model="profile.languages" placeholder="zh, en, ja, ko"/></label>
                <label>预编译热词 ID<input v-model.trim="profile.vocabularyId" /></label>
                <label class="wide">即时热词与权重<textarea v-model="profile.hotwords" placeholder='{"道家": 5, "DaoWave": 50}' /></label>
                <small class="wide">说话人分离会关闭语言提示和方言保留。说话人编号按音频片段重新计算。</small>
              </template>
              <label class="wide">识别上下文<textarea v-model="profile.context" maxlength="400" placeholder="人名、专有名词或领域词表"/></label>
            </template>
            <template v-else>
              <label>温度<input type="number" min="0" max="2" step="0.1" v-model.number="profile.temperature"/></label>
              <label class="wide">补充翻译要求<textarea v-model="profile.instruction" maxlength="1000" placeholder="例如：保留人名，使用自然简洁的中文"/></label>
            </template>
          </div>
        </details>
        <footer>
          <button @click="change(null)">移除配置</button>
          <button v-if="stored" @click="run(test)">测试已保存模型</button>
          <button class="accent" @click="run(save)">保存全部</button>
        </footer>
      </template>
      <small>密钥保存在系统凭据中。外部请求可能收费，提交任务前会提示发送内容。隐私库不使用外部服务。</small>
    </fieldset>
  </section>
</template>

<style scoped>
.services { font-size:13px; padding-bottom:8px; }
header,footer,.check,.empty div { display:flex; align-items:center; justify-content:space-between; gap:8px; }
.banner { position:sticky; top:0; z-index:1; background:var(--surface); padding:6px 0; }
fieldset { min-width:0; padding:0; border:0; margin:0; }
.grid,.slots { display:grid; gap:12px; grid-template-columns:repeat(2,minmax(0,1fr)); margin:14px 0; }
.grid label { display:flex; flex-direction:column; gap:6px; }
.grid label.check { flex-direction:row; }
.wide { grid-column:1/-1; }
.grid input:not([type=checkbox]),.grid select,.grid textarea { width:100%; min-width:0; background:var(--hover); border:1px solid var(--line); border-radius:9px; padding:9px; font-size:13px; color:var(--text); }
.grid textarea { resize:vertical; min-height:55px; }
.grid option { background:var(--surface); }
.slots { grid-template-columns:repeat(4,minmax(0,1fr)); gap:7px; margin:20px 0; }
.slots button { display:block; text-align:left; border:1px solid var(--line); padding:10px; }
.slots span { display:block; overflow:hidden; text-overflow:ellipsis; white-space:nowrap; }
button { padding:9px 12px; color:var(--secondary); font-size:13px; }
button[aria-pressed=true],.accent { color:var(--accent); background:var(--tint); border-color:var(--accent); }
.empty { display:grid; justify-items:center; gap:12px; padding:19px 0; background:var(--hover); border-radius:12px; }
details,footer { padding:15px 0; border-bottom:1px solid var(--line); }
summary { cursor:pointer; color:var(--accent); }
p { margin:6px 0; overflow-wrap:anywhere; }
p[role=status] { color:var(--accent); }
@media(max-width:520px){ .slots {grid-template-columns:repeat(2,minmax(0,1fr))} .grid:not(.routes){grid-template-columns:minmax(0,1fr)} footer {flex-wrap:wrap} }
</style>
