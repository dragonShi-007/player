import { computed, provide, ref, shallowRef } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { readPreference } from './learning/lyric-window.js'
import { collectionKey, validLists, trackKey, editList, groupsFor } from './learning/music-collection.js'

export const collection = Symbol('collection')
export function useCollection(tracks, desktop, notify) {
  const lists = shallowRef([]), view = ref('all'), selected = ref('')
  const source = shallowRef(null), scanning = ref(false)
  if (desktop) {
    try { lists.value = validLists(readPreference(collectionKey) ?? []) } catch (e) { notify(e) }
  }
  const groups = computed(() => groupsFor(tracks.value, view.value, lists.value))
  const group = computed(() => groups.value.find(g => g.key === selected.value))
  // Browsing another album must not change what the transport controls play.
  const queue = computed(() => {
    const from = source.value
    if (!from) return tracks.value
    return groupsFor(tracks.value, from.view, lists.value).find(g => g.key === from.key)?.tracks ?? tracks.value
  })
  function start() {
    source.value = group.value ? { view: view.value, key: group.value.key } : null
  }
  function store(next) {
    if (desktop) {
      try { localStorage.setItem(collectionKey, JSON.stringify(next)) }
      catch { throw Error('无法保存歌单，请检查本地存储空间') }
    }
    lists.value = next
  }
  function change(name, action, value) {
    store(editList(lists.value, name, action, value))
    if (action === 'rename' || action === 'delete') {
      const next = action === 'rename' ? value.trim() : ''
      if (view.value === 'lists' && selected.value === name) selected.value = next
      if (source.value?.view === 'lists' && source.value.key === name) source.value = next ? { view: 'lists', key: next } : null
    }
  }
  function forget(key) {
    try { store(lists.value.map(l => ({ ...l, paths: l.paths.filter(p => p !== key) }))) } catch (e) { notify(e) }
  }
  let again = false
  async function index() {
    if (!desktop || !tracks.value.length) return
    if (scanning.value) { again = true; return }
    scanning.value = true
    try {
      const tags = await invoke('music_tags')
      if (tags) tracks.value = tracks.value.map(track => {
        const data = tags[track.path]
        return data ? { ...track, ...data, title: data.title || track.title } : track
      })
    } catch (e) { notify(e) }
    finally {
      scanning.value = false
      if (again) { again = false; void index() }
    }
  }
  provide(collection, { lists, view, selected, group, groups, scanning, change })
  return { queue, start, source, scanning, forget, lists, store, view, selected, index }
}
