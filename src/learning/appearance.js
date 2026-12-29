export const scenes = [
  { id: 'pulse', name: '流光声场', title: '随心听', image: new URL('../assets/pulse.svg', import.meta.url).href },
  { id: 'ink', name: '水墨山川', title: '上善若水', image: new URL('../assets/ink.webp', import.meta.url).href },
  { id: 'bamboo', name: '竹林清韵', title: '清风入竹', image: new URL('../assets/bamboo.webp', import.meta.url).href },
  { id: 'stars', name: '星河夜色', title: '星河入梦', image: new URL('../assets/stars.webp', import.meta.url).href }
]

export function sceneFor(id) {
  return scenes.find(scene => scene.id === id) || scenes[0]
}

// A missing or failed cover must not leave the previous song's colors behind.
export function albumStyle(enabled, theme, player) {
  if (!enabled || theme === 'oled' || !player?.thumbnail || !Number.isFinite(player.hue)) return null
  return { '--album-hue': player.hue }
}
