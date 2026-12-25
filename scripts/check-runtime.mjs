import { spawnSync } from 'node:child_process'
import { existsSync } from 'node:fs'

const windows = process.platform === 'win32'
const bundled = process.argv.includes('--bundled')
const runtime = 'src-tauri/runtime'
const python = `${runtime}/python/${windows ? 'python.exe' : 'bin/python3'}`
const venv = windows ? '.venv/Scripts/python.exe' : '.venv/bin/python3'
const interpreter = !bundled && existsSync(venv) ? venv
  : bundled || existsSync(python) ? python : windows ? 'python' : 'python3'

function check(name, command, args) {
  const result = spawnSync(command, args, { timeout: 10000, encoding: 'utf8', env: { ...process.env, PYTHONNOUSERSITE: '1' } })
  const ok = result.status === 0
  console.log(`${ok ? '可用' : '缺失或无法运行'}：${name} (${command})`)
  if (!ok) process.exitCode = 1
}

check('Python', interpreter, ['--version'])
check('faster-whisper', interpreter, ['-c', 'import faster_whisper'])
for (const program of ['ffmpeg', 'ffprobe']) {
  const path = `${runtime}/ffmpeg/${program}${windows ? '.exe' : ''}`
  check(program, bundled || existsSync(path) ? path : program, ['-version'])
}
if (process.exitCode) console.error('自动生成字幕需要以上依赖。手动导入字幕和播放视频不受影响。')
else console.log('程序依赖已就绪。语音模型和本机 Ollama 请在桌面端「生成」中检查。')
