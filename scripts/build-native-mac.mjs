import { execFileSync } from 'node:child_process'
import { chmodSync, copyFileSync, cpSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, renameSync, rmSync, symlinkSync, writeFileSync } from 'node:fs'
import { dirname, join, resolve } from 'node:path'

const run = (cmd, ...args) => execFileSync(cmd, args, { stdio: 'inherit' })
const copy = (src, dst) => {
  mkdirSync(dirname(dst), { recursive:true })
  copyFileSync(src, dst)
}

// Keep Finder associations in sync with the extensions accepted by the core.
// Alternate rank offers Open With without taking over the user's default app.
export function documentTypes() {
  const types = [['video', '视频', 'public.movie'], ['audio', '音乐', 'public.audio']]
  const strings = values => '<array>' + values.map(value => '<string>' + value + '</string>').join('') + '</array>'
  const entries = types.map(([kind, label, type]) => {
    const extensions = JSON.parse(readFileSync('src/learning/' + kind + '-extensions.json', 'utf8'))
    return '<dict><key>CFBundleTypeName</key><string>DaoWave ' + label + '</string>' +
      '<key>CFBundleTypeRole</key><string>Viewer</string><key>LSHandlerRank</key><string>Alternate</string>' +
      '<key>LSItemContentTypes</key>' + strings([type]) + '</dict>' +
      '<dict><key>CFBundleTypeName</key><string>DaoWave ' + label + '文件</string>' +
      '<key>CFBundleTypeRole</key><string>Viewer</string><key>LSHandlerRank</key><string>Alternate</string>' +
      '<key>CFBundleTypeExtensions</key>' + strings(extensions) + '</dict>'
  })
  return '<key>CFBundleDocumentTypes</key><array>' + entries.join('') + '</array>'
}

export function buildNative({ fast, lite, mpv, stage }) {
  const { version, identifier } = JSON.parse(readFileSync('src-tauri/tauri.conf.json', 'utf8'))
  const arch = process.arch === 'arm64' ? 'aarch64' : 'x86_64'
  const target = (process.arch === 'arm64' ? 'arm64' : 'x86_64') + '-apple-macosx' + process.env.MACOSX_DEPLOYMENT_TARGET
  const identity = process.env.APPLE_SIGNING_IDENTITY?.trim() || '-'
  const sign = path => run('codesign', '--force', '--sign', identity, path)
  const release = resolve(process.env.CARGO_TARGET_DIR || 'src-tauri/target', 'release')
  const bundle = join(release, 'bundle')
  stage('编译原生 Rust 播放核心')
  run('cargo', 'build', '--release', '--locked', '--manifest-path', 'macos/Core/Cargo.toml', '--target-dir', dirname(release))
  mkdirSync(join(bundle, 'macos'), { recursive:true })
  const tmp = mkdtempSync(join(bundle, '.native-'))
  const folder = join(tmp, 'image')
  const app = join(folder, 'DaoWave.app')
  const contents = join(app, 'Contents')
  const bin = join(contents, 'MacOS')
  const executable = join(bin, 'DaoWave')
  const frameworks = join(contents, 'Frameworks')
  try {
    mkdirSync(bin, { recursive:true })
    copy('src-tauri/icons/icon.icns', join(contents, 'Resources/DaoWave.icns'))
    copy('LICENSE-THIRD-PARTY.md', join(contents, 'Resources/licenses/THIRD-PARTY.md'))
    copy('licenses/YAMNet.txt', join(contents, 'Resources/licenses/YAMNet.txt'))
    cpSync('licenses/mpv', join(contents, 'Resources/licenses/mpv'), { recursive:true })
    for (const [dest, src] of Object.entries(mpv)) copy(src, join(contents, dest))
    const core = join(frameworks, 'libdao_core.dylib')
    copy(join(release, 'libdao_core.dylib'), core)
    run('install_name_tool', '-id', '@rpath/libdao_core.dylib', core)
    for (const name of readdirSync(frameworks)) sign(join(frameworks, name))
    for (const name of lite ? ['ffmpeg'] : ['ffmpeg', 'learning-engine']) {
      const dst = join(bin, name)
      copy('src-tauri/binaries/' + name + '-' + arch + '-apple-darwin', dst)
      chmodSync(dst, 0o755)
      sign(dst)
    }
    const properties = {
      CFBundleExecutable:'DaoWave', CFBundleName:'DaoWave', CFBundleIdentifier:identifier,
      NSCameraUsageDescription:'在视频库中预览和录制摄像头画面，录像仅保存到本机或你选择的磁盘。',
      NSMicrophoneUsageDescription:'录像时同步录制麦克风声音，与摄像头画面一起保存到普通视频库。',
      CFBundleIconFile:'DaoWave.icns', CFBundlePackageType:'APPL', CFBundleVersion:version,
      CFBundleShortVersionString:version, CFBundleDevelopmentRegion:'zh_CN',
      LSMinimumSystemVersion:process.env.MACOSX_DEPLOYMENT_TARGET,
      LSApplicationCategoryType:'public.app-category.entertainment'
    }
    const entries = Object.entries(properties).map(([key, value]) => '<key>'+key+'</key><string>'+value+'</string>')
    writeFileSync(join(contents, 'Info.plist'), '<?xml version="1.0" encoding="UTF-8"?>\n<plist version="1.0"><dict>' +
      entries.join('\n') + documentTypes() + '<key>NSHighResolutionCapable</key><true/></dict></plist>')
    run('plutil', '-lint', join(contents, 'Info.plist'))
    stage('编译 SwiftUI 和 AppKit')
    const sources = readdirSync('macos/DaoWave').filter(f => f.endsWith('.swift')).sort().map(f => join('macos/DaoWave', f))
    run('xcrun', '--sdk', 'macosx', 'swiftc', '-swift-version', '5', '-parse-as-library', '-target', target,
      fast ? '-Onone' : '-O', '-import-objc-header', 'macos/Core.h', ...sources,
      '-L', frameworks, '-ldao_core', '-Xlinker', '-rpath', '-Xlinker', '@executable_path/../Frameworks', '-o', executable)
    sign(app)
    stage('校验签名、原生依赖和 libmpv 音视频解码')
    run('codesign', '--verify', '--deep', '--strict', app)
    if (/WebKit\.framework/.test(execFileSync('otool', ['-L', executable], { encoding:'utf8' }))) throw Error('原生播放器不应链接 WebKit')
    run(join(bin, 'ffmpeg'), '-version')
    const check = (program, flag, timeout) => execFileSync(program, [flag], { cwd:tmp, stdio:'inherit', timeout })
    check(executable, '--check-bundled-audio', 60000)
    if (!lite) check(join(bin, 'learning-engine'), '--self-check', 120000)
    if (!fast) {
      stage('制作 macOS 磁盘映像')
      symlinkSync('/Applications', join(folder, 'Applications'))
      const name = 'DaoWave_' + version + '_' + arch + '.dmg'
      run('hdiutil', 'create', '-volname', 'DaoWave', '-srcfolder', folder, '-format', 'UDZO', join(tmp, name))
      run('hdiutil', 'verify', join(tmp, name))
      mkdirSync(join(bundle, 'dmg'), { recursive:true })
      renameSync(join(tmp, name), join(bundle, 'dmg', name))
    }
    const dest = join(bundle, 'macos/DaoWave.app')
    const old = join(tmp, 'previous.app')
    if (existsSync(dest)) renameSync(dest, old)
    try { renameSync(app, dest) } catch (error) {
      if (existsSync(old)) renameSync(old, dest)
      throw error
    }
    console.log(dest)
  } finally {
    rmSync(tmp, { recursive:true, force:true })
  }
}
