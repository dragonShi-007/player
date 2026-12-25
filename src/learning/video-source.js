export const VIDEO_JOB_ID = /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/
export const VIDEO_SUBTITLE_MODES = [
  { key: 'bilingual', label: '中英双语', language: 'zh' },
  { key: 'zh', label: '中文', language: 'zh' },
  { key: 'en', label: 'English', language: 'en' }
]
export const VIDEO_ACTIVE_STATES = new Set(['queued', 'extracting', 'transcribing', 'translating', 'encoding', 'muxing'])
export const EMPTY_VIDEO_SOURCE = JSON.stringify({ id: '', title: '本地视频', subtitles: 'bilingual' }, null, 2)

export function parseVideoSource(source) {
  if (typeof source !== 'string' || source.length > 4096) throw new Error('视频块配置过长')
  let value
  try { value = JSON.parse(source) } catch { throw new Error('视频块需要有效的 JSON 配置') }
  if (!value || typeof value !== 'object' || Array.isArray(value)) throw new Error('视频块配置必须是 JSON 对象')
  if (value.id !== '' && !VIDEO_JOB_ID.test(value.id)) throw new Error('视频只能引用已导入本机的视频任务')
  if (typeof value.title !== 'string' || value.title.length > 240 || /[\x00-\x1f]/u.test(value.title)) throw new Error('视频标题无效')
  if (!['bilingual', 'zh', 'en', 'off'].includes(value.subtitles)) throw new Error('视频字幕选项无效')
  return { id: value.id, title: value.title, subtitles: value.subtitles }
}

export function videoFileUrl(id, name, download = false) {
  if (!VIDEO_JOB_ID.test(id) || !/^(?:playback|preview\.mp4|subtitled\.mp4|edited\.mp4|source|(?:zh|en|bilingual)\.(?:vtt|srt))$/.test(name)) throw new Error('视频资源引用无效')
  return `/__learn-site/video-subtitles/jobs/${id}/files/${name}${download ? '?download=1' : ''}`
}

export function videoPlaybackUrl(id, job) {
  return videoFileUrl(id, job.playback ? 'playback' : 'preview.mp4') + (job.mediaRevision ? `?revision=${encodeURIComponent(job.mediaRevision)}` : '')
}

export function setSubtitleMode(video, mode) {
  for (const track of Array.from(video.textTracks || [])) {
    const item = VIDEO_SUBTITLE_MODES.find(item => item.label === track.label)
    const next = item?.key === mode ? 'showing' : 'disabled'
    if (track.mode !== next) track.mode = next
  }
}
