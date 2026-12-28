export function bytes(n = 0) {
  const i = Math.max(0, Math.min(4, Math.floor(Math.log2(n || 1) / 10)))
  return (n / 1024 ** i).toFixed(i ? 1 : 0) + ' ' + ['B', 'KiB', 'MiB', 'GiB', 'TiB'][i]
}

export function clock(value = 0) {
  const seconds = Number.isFinite(value) ? Math.max(0, Math.floor(value)) : 0
  const hours = Math.floor(seconds / 3600)
  const pad = n => String(n).padStart(2, '0')
  return (hours ? hours + ':' : '') + pad(Math.floor(seconds / 60) % 60) + ':' + pad(seconds % 60)
}

export function videoLibrarySize(videos) {
  return bytes(videos.reduce((total, item) => total + (item.bytes || 0), 0))
}
