import { spawnSync } from 'node:child_process'

const python = process.env.PYTHON || (process.platform === 'win32' ? 'python' : 'python3')
const result = spawnSync(python, ['-m', 'unittest', 'discover', '-s', 'tests/python', '-p', '*_test.py'], {
  stdio: 'inherit',
  env: { ...process.env, PYTHONUTF8: '1' }
})
if (result.error) console.error(`无法启动 ${python}，请通过 PYTHON 指定 Python 3 解释器。`)
process.exitCode = result.status ?? 1
