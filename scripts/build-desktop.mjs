import { execFileSync, spawnSync } from 'node:child_process'
import { readFileSync, createReadStream } from 'node:fs'
import { createHash } from 'node:crypto'
import { join, resolve } from 'node:path'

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
if (!engineOnly) run(process.execPath, 'scripts/install-vlc.mjs')

const envPath = join('.runtime-cache', `python-${process.arch}${mlx ? '-mlx' : ''}`)
const python = join(envPath, windows ? 'Scripts/python.exe' : 'bin/python')
const system = process.env.PYTHON || (windows ? 'python' : 'python3.11')
const check = spawnSync(system, ['-c', 'import platform, sys; print(platform.machine().lower()); sys.exit(sys.version_info[:2] != (3, 11))'], { encoding: 'utf8' })
if (check.status !== 0 || !({ x64: ['x86_64', 'amd64'], arm64: ['arm64'] })[process.arch].includes(check.stdout.trim())) {
  console.error(`构建需要与 Node 架构一致的 Python 3.11 (${process.arch})，请通过 PYTHON 指定解释器。使用完整安装包的用户无需安装 Python。`)
  process.exit(1)
}
run(system, '-m', 'venv', envPath)
process.env.CMAKE_ARGS = `-DGGML_NATIVE=OFF -DGGML_METAL=${process.platform === 'darwin' ? 'ON' : 'OFF'} -DGGML_OPENMP=OFF -DGGML_AVX512=OFF -DGGML_AVX2=OFF -DGGML_FMA=OFF -DGGML_F16C=OFF`
process.env.MACOSX_DEPLOYMENT_TARGET = mlx ? '14.0' : '12.0'
run(python, '-m', 'pip', 'install', '--disable-pip-version-check', '-r', 'worker/engine-requirements.txt',
  ...(mlx ? ['-r', 'worker/mlx-requirements.txt'] : []))
run(python, 'scripts/build-engine.py')
if (!engineOnly) {
  const lite = process.argv.includes('--lite')
  const signed = !!process.env.DAOWAVE_UPDATE_URL
  if (!signed) { delete process.env.DAOWAVE_UPDATE_URL; delete process.env.DAOWAVE_UPDATE_PUBKEY }
  if (signed && (!process.env.DAOWAVE_UPDATE_URL.startsWith('https://') ||
      !process.env.DAOWAVE_UPDATE_PUBKEY || !process.env.TAURI_SIGNING_PRIVATE_KEY)) {
    throw Error('自动更新需要 HTTPS 地址、更新公钥和 Tauri 构建签名密钥')
  }
  delete process.env.DAOWAVE_ENGINE_HASH
  if (lite) {
    const target = windows ? 'x86_64-pc-windows-msvc.exe' : (process.arch === 'arm64' ? 'aarch64' : 'x86_64') + '-apple-darwin'
    const file = 'src-tauri/binaries/learning-engine-' + target
    const hash = createHash('sha256')
    for await (const chunk of createReadStream(file)) hash.update(chunk)
    process.env.DAOWAVE_ENGINE_HASH = hash.digest('hex')
    console.log('配套引擎', file, process.env.DAOWAVE_ENGINE_HASH)
  } else delete process.env.DAOWAVE_ENGINE_URL
  const plugins = signed ? { updater:{ pubkey:process.env.DAOWAVE_UPDATE_PUBKEY } } : {}
  const cli = 'node_modules/@tauri-apps/cli/tauri.js'
  const { productName, mainBinaryName } = JSON.parse(readFileSync('src-tauri/tauri.conf.json', 'utf8'))
  const release = resolve(process.env.CARGO_TARGET_DIR || 'src-tauri/target', 'release')
  const app = join(release, 'bundle/macos', `${productName}.app`)
  if (windows) {
    const config = JSON.parse(readFileSync('src-tauri/tauri.ai.conf.json', 'utf8'))
    if (lite) config.bundle.externalBin = ['binaries/ffmpeg']
    config.plugins = plugins
    config.bundle.createUpdaterArtifacts = signed
    if (process.env.PLAYER_OFFLINE_INSTALLER === '1') {
      config.bundle.windows = { webviewInstallMode: { type: 'offlineInstaller' } }
    }
    run(process.execPath, cli, 'build', '--config', JSON.stringify(config), '--bundles', 'nsis')
  } else {
    const arch = process.arch === 'arm64' ? 'aarch64' : 'x86_64'
    const files = lite ? {} : { 'MacOS/learning-engine': resolve(`src-tauri/binaries/learning-engine-${arch}-apple-darwin`) }
    const macOS = { files, ...(mlx ? { minimumSystemVersion: '14.0' } : {}) }
    const config = JSON.stringify({ plugins, bundle: { macOS, createUpdaterArtifacts:signed, externalBin: ['binaries/ffmpeg'] } })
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
