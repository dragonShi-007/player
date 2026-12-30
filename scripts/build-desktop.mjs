import { execFileSync, spawnSync } from 'node:child_process'
import { readFileSync, createReadStream } from 'node:fs'
import { createHash } from 'node:crypto'
import { join, resolve } from 'node:path'
import { ensureNodeDependencies } from './ensure-node.mjs'

// Also apply these defaults when called directly on Windows or Intel Macs.
process.env.PIP_INDEX_URL ||= 'https://pypi.tuna.tsinghua.edu.cn/simple'
process.env.PIP_RETRIES ||= '4'
process.env.RUSTUP_DIST_SERVER ||= 'https://rsproxy.cn'
process.env.RUSTUP_UPDATE_ROOT ||= 'https://rsproxy.cn/rustup'
if (!process.env.TAURI_BUNDLER_TOOLS_GITHUB_MIRROR) {
  process.env.TAURI_BUNDLER_TOOLS_GITHUB_MIRROR_TEMPLATE ||=
    'https://mirrors.sjtug.sjtu.edu.cn/github-release/<owner>/<repo>/releases/download/<version>/<asset>'
}

const windows = process.platform === 'win32'
if (!(windows && process.arch === 'x64') && !(process.platform === 'darwin' && ['arm64', 'x64'].includes(process.arch))) {
  throw new Error('仅支持在 Windows x64、macOS Apple Silicon 或 Intel 上原生打包')
}
function run(command, ...args) {
  const result = spawnSync(command, args, { stdio: 'inherit' })
  if (result.error) throw result.error
  if (result.status !== 0) process.exit(result.status ?? 1)
}

const engineOnly = process.argv.includes('--engine-only')
const mlx = process.env.PLAYER_MLX === '1'
if (mlx && (process.platform !== 'darwin' || process.arch !== 'arm64')) {
  throw new Error('MLX 加速版需要在 Apple Silicon Mac 上构建')
}
if (!engineOnly) {
  ensureNodeDependencies()
  run(process.execPath, 'scripts/install-vlc.mjs')
}

const envPath = join('.runtime-cache', `python-${process.arch}${mlx ? '-mlx' : ''}`)
const python = join(envPath, windows ? 'Scripts/python.exe' : 'bin/python')
const system = process.env.PYTHON || (windows ? 'python' : 'python3.11')
function compatiblePython(command, virtual = false) {
  const probe = `import platform, sys, venv
print(platform.machine().lower())
if ${virtual ? 'True' : 'False'}:
    import pip
    if sys.prefix == sys.base_prefix: sys.exit(1)
sys.exit(sys.version_info[:2] != (3, 11) or sys.maxsize < 2**32)`
  const check = spawnSync(command, ['-c', probe], { encoding: 'utf8' })
  return check.status === 0 && ({ x64: ['x86_64', 'amd64'], arm64: ['arm64'] })[process.arch].includes(check.stdout.trim())
}
if (compatiblePython(python, true)) {
  console.log('复用 Python 3.11 构建环境', envPath)
} else {
  if (!compatiblePython(system)) {
    throw new Error(`构建需要与 Node 架构一致的 Python 3.11 (${process.arch})，请通过 PYTHON 指定解释器。`)
  }
  run(system, '-m', 'venv', envPath)
  if (!compatiblePython(python, true)) throw new Error(`无法准备构建环境，请检查 ${envPath}`)
}
process.env.CMAKE_ARGS = `-DGGML_NATIVE=OFF -DGGML_METAL=${process.platform === 'darwin' ? 'ON' : 'OFF'} -DGGML_OPENMP=OFF -DGGML_AVX512=OFF -DGGML_AVX2=OFF -DGGML_FMA=OFF -DGGML_F16C=OFF`
process.env.MACOSX_DEPLOYMENT_TARGET = mlx ? '14.0' : '12.0'
const requirements = ['-r', 'worker/engine-requirements.txt']
if (mlx) requirements.push('-r', 'worker/mlx-requirements.txt')
// Let pip evaluate version ranges and transitive dependencies locally, without contacting an index.
const install = ['-m', 'pip', 'install', '--disable-pip-version-check']
const plan = spawnSync(python, [...install, '--dry-run', '--no-index', '--no-input', '--quiet', '--report', '-', ...requirements],
  { encoding: 'utf8', maxBuffer: 16 * 1024 * 1024 })
if (plan.status === 0 && JSON.parse(plan.stdout).install.length === 0) console.log('本机 Python 依赖已满足，跳过安装。')
else run(python, ...install, ...requirements)
run(python, 'scripts/build-engine.py')
if (!engineOnly) {
  const lite = process.argv.includes('--lite')
  delete process.env.DAOWAVE_ENGINE_HASH
  if (lite) {
    const target = windows ? 'x86_64-pc-windows-msvc.exe' : (process.arch === 'arm64' ? 'aarch64' : 'x86_64') + '-apple-darwin'
    const file = 'src-tauri/binaries/learning-engine-' + target
    const hash = createHash('sha256')
    for await (const chunk of createReadStream(file)) hash.update(chunk)
    process.env.DAOWAVE_ENGINE_HASH = hash.digest('hex')
    console.log('配套引擎', file, process.env.DAOWAVE_ENGINE_HASH)
  } else delete process.env.DAOWAVE_ENGINE_URL
  const cli = 'node_modules/@tauri-apps/cli/tauri.js'
  const { productName, mainBinaryName } = JSON.parse(readFileSync('src-tauri/tauri.conf.json', 'utf8'))
  const release = resolve(process.env.CARGO_TARGET_DIR || 'src-tauri/target', 'release')
  const app = join(release, 'bundle/macos', `${productName}.app`)
  if (windows) {
    const config = JSON.parse(readFileSync('src-tauri/tauri.ai.conf.json', 'utf8'))
    if (lite) config.bundle.externalBin = ['binaries/ffmpeg']
    if (process.env.PLAYER_OFFLINE_INSTALLER === '1') {
      config.bundle.windows = { webviewInstallMode: { type: 'offlineInstaller' } }
    }
    run(process.execPath, cli, 'build', '--config', JSON.stringify(config), '--bundles', 'nsis')
  } else {
    const arch = process.arch === 'arm64' ? 'aarch64' : 'x86_64'
    const files = lite ? {} : { 'MacOS/learning-engine': resolve(`src-tauri/binaries/learning-engine-${arch}-apple-darwin`) }
    const macOS = { files, ...(mlx ? { minimumSystemVersion: '14.0' } : {}) }
    const config = JSON.stringify({ bundle: { macOS, externalBin: ['binaries/ffmpeg'] } })
    run(process.execPath, cli, 'build', '--config', config, '--bundles', 'app,dmg')

    run('codesign', '--verify', '--deep', '--strict', app)
    run(join(app, 'Contents/MacOS/ffmpeg'), '-version')
    if (!lite) execFileSync(join(app, 'Contents/MacOS/learning-engine'), ['--self-check'], {
      cwd: '.runtime-cache', stdio: 'inherit', timeout: 120_000
    })
  }
  const player = windows ? join(release, `${mainBinaryName}.exe`) : join(app, 'Contents/MacOS', mainBinaryName)
  execFileSync(player, ['--check-bundled-audio'], { cwd: '.runtime-cache', stdio: 'inherit', timeout: 60_000 })
}
