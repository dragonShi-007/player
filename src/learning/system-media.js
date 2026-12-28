// The system may deliver a late command for a song that has already ended.
// Play and Pause are requests for a specific state, never blind toggles.
export function handleMediaCommand(event, media, target, step) {
  if (!media || !target || event?.revision !== media.revision || target.loading || target.conversion || target.failure) return
  const { action, position } = event
  if (action === 'previous' || action === 'next') {
    if (media.kind === 'audio') step(action)
    return
  }
  if (action === 'toggle' || (action === 'play' && !target.playing) || (action === 'pause' && target.playing)) {
    return target.toggle()
  }
  if (action === 'stop' && target.playing) return target.toggle()
  if (!Number.isFinite(target.duration) || target.duration <= 0) return
  const time = action === 'seek' ? position : action === 'back' ? target.current - 5 : action === 'forward' ? target.current + 5 : null
  if (Number.isFinite(time)) return target.seek(Math.max(0, Math.min(time, target.duration)))
}

const browserCommands = {
  play: 'play', pause: 'pause', stop: 'stop', seekto: 'seek', seekbackward: 'back',
  seekforward: 'forward', nexttrack: 'next', previoustrack: 'previous'
}

export function updateBrowserSession(session, state, dispatch) {
  if (!session) return
  if (!state || state.metadata) {
    const meta = state?.metadata
    // Partial implementations may support media keys but reject artwork.
    try {
      session.metadata = meta ? new MediaMetadata({
        title: meta.title, artist: meta.artist, album: meta.album,
        artwork: meta.artwork ? [{ src: meta.artwork, type: 'image/jpeg' }] : []
      }) : null
    } catch { session.metadata = null }
    for (const [key, action] of Object.entries(browserCommands)) {
      const musicOnly = action === 'next' || action === 'previous'
      const handler = state && (!musicOnly || state.audio)
        ? event => dispatch({ action, revision: state.revision, position: event?.seekTime }) : null
      try { session.setActionHandler(key, handler) } catch { /* Optional browser command. */ }
    }
  }
  session.playbackState = !state ? 'none' : state.playing ? 'playing' : 'paused'
  if (state?.duration) session.setPositionState?.({
    duration: state.duration, position: state.position, playbackRate: state.rate
  })
  else session.setPositionState?.()
}
