export const collectionKey = 'custom-playlists-v1'
export const trackKey = track => track.path || track.url

export function validLists(input) {
  if (!Array.isArray(input) || input.length > 200) throw Error('歌单数量超出限制')
  const names = new Set()
  return input.map(item => {
    const name = typeof item?.name === 'string' ? item.name.trim() : ''
    if (!name || name.length > 50 || names.has(name)) throw Error('请输入不重复的歌单名称，最多 50 字')
    names.add(name)
    if (!Array.isArray(item.paths) || item.paths.some(key => !key || typeof key !== 'string')) throw Error('无效的歌单文件')
    return { name, paths: [...new Set(item.paths)] }
  })
}

export function groupsFor(tracks, view, lists) {
  if (view === 'lists') {
    const library = new Map(tracks.map(t => [trackKey(t), t]))
    return lists.map(({ name, paths }) => ({ key: name, name, tracks: paths.map(p => library.get(p)).filter(Boolean) }))
  }
  if (view === 'all') return []
  const groups = new Map()
  for (const track of tracks) {
    const artist = track.artist || '未知歌手'
    const name = view === 'artist' ? artist : track.album || '未知专辑'
    const detail = view === 'album' && track.album ? track.albumArtist || artist : ''
    const key = JSON.stringify([name, detail])
    if (!groups.has(key)) groups.set(key, { key, name, detail, tracks: [] })
    groups.get(key).tracks.push(track)
  }
  const sorted = [...groups.values()].sort((a, b) => a.name.localeCompare(b.name, 'zh-CN'))
  if (view === 'album') for (const group of sorted) {
    group.tracks.sort((a,b) => (a.disc || 1) - (b.disc || 1) || (a.number || 0) - (b.number || 0))
  }
  return sorted
}

export function editList(lists, name, action, value) {
  if (action === 'create') return validLists([...lists, { name: value, paths: [] }])
  if (!lists.some(item => item.name === name)) throw Error('此歌单已删除')
  if (action === 'delete') return lists.filter(item => item.name !== name)
  return validLists(lists.map(item => {
    if (item.name !== name) return item
    const paths = [...item.paths]
    const at = paths.indexOf(value)
    if (action === 'rename') return { name: value, paths }
    if (action === 'add') paths.push(value)
    if (action === 'remove' && at >= 0) paths.splice(at, 1)
    if (action === 'up' && at > 0) paths.splice(at - 1, 0, ...paths.splice(at, 1))
    if (action === 'down' && at >= 0 && at + 1 < paths.length) paths.splice(at + 1, 0, ...paths.splice(at, 1))
    return { name, paths }
  }))
}
