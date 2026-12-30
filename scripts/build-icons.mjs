import { execFileSync } from 'node:child_process'
import { copyFileSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

const cli = createRequire(import.meta.url).resolve('@tauri-apps/cli/tauri.js')
const source = 'src/assets/daowave.svg'
const icons = 'src-tauri/icons'
const svg = readFileSync(source, 'utf8')
const waves = svg.match(/<g id="waves">([\s\S]*?)<\/g>/)?.[1]
if (!waves) throw new Error('DaoWave SVG is missing the waves group')

function generate(input, output, ...options) {
  execFileSync(process.execPath, [cli, 'icon', input, '-o', output, ...options], { stdio: 'inherit' })
}

const temp = mkdtempSync(join(tmpdir(), 'daowave-icons-'))
try {
  generate(source, icons, '--ios-color', '#101628')

  // macOS uses an inset tile in the Dock. Keep the Windows and web versions full-size.
  const mac = join(temp, 'dock.svg')
  writeFileSync(mac, svg.replace('viewBox="0 0 512 512"', 'viewBox="-47 -47 606 606"'))
  generate(mac, temp)
  copyFileSync(join(temp, 'icon.icns'), join(icons, 'icon.icns'))

  // The menu bar supplies the tint. Only the two wave silhouettes contribute alpha.
  const menu = join(temp, 'menu.svg')
  writeFileSync(menu, `<svg xmlns="http://www.w3.org/2000/svg" width="384" height="384" viewBox="64 64 384 384">
    ${waves.replace(/fill="[^"]*"/g, 'fill="black"')}
  </svg>`)
  generate(menu, temp, '-p', '36')
  copyFileSync(join(temp, '36x36.png'), join(icons, 'menu-template.png'))
} finally {
  rmSync(temp, { recursive: true, force: true })
}
