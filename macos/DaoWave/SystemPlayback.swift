import AppKit
import MediaPlayer

// Command handlers are scoped to a single public playback session. A queued
// headset event from that session cannot operate on a subsequent vault item.
@MainActor
final class SystemPlayback {
    private var handlers: [(MPRemoteCommand,Any)] = []
    private var session = UUID()
    private var lastPause: Bool?
    private var lastTime = -1.0
    private var fields: Object = [:]

    private func bind(_ command:MPRemoteCommand, player:Player,
                      action:@escaping @MainActor (Player,Double?) -> Void) {
        let token = session
        command.isEnabled = true
        let handler = command.addTarget { [weak self, weak player] event in
            let target = (event as? MPChangePlaybackPositionCommandEvent)?.positionTime
            DispatchQueue.main.async {
                guard self?.session == token, let player = player,
                      player.playing?.isPublic == true, player.section != .vault else { return }
                action(player,target)
            }
            return .success
        }
        handlers.append((command,handler))
    }

    func begin(_ player:Player) {
        clear()
        guard player.options.systemControls, player.playing?.isPublic == true, player.section != .vault else { return }
        let center = MPRemoteCommandCenter.shared()
        bind(center.playCommand,player:player) { p,_ in p.control("pause",false) }
        bind(center.pauseCommand,player:player) { p,_ in p.control("pause",true) }
        bind(center.togglePlayPauseCommand,player:player) { p,_ in p.control("pause",!p.paused) }
        bind(center.previousTrackCommand,player:player) { p,_ in p.advance(-1) }
        bind(center.nextTrackCommand,player:player) { p,_ in p.advance(1) }
        center.previousTrackCommand.isEnabled = player.canAdvance(-1)
        center.nextTrackCommand.isEnabled = player.canAdvance(1)
        bind(center.changePlaybackPositionCommand,player:player) { p,time in
            guard let time = time, time.isFinite else { return }
            p.control("seek",min(max(0,time),p.duration))
        }
        metadata(player)
    }

    func metadata(_ player:Player) {
        guard !handlers.isEmpty, let item = player.playing, item.isPublic, player.section != .vault else { return }
        fields = [MPMediaItemPropertyTitle:item.title, MPMediaItemPropertyPlaybackDuration:player.duration]
        if item.kind == "music" {
            fields[MPMediaItemPropertyArtist] = player.detail
            fields[MPMediaItemPropertyAlbumTitle] = item.album
            if let image = player.cover {
                fields[MPMediaItemPropertyArtwork] = MPMediaItemArtwork(boundsSize:image.size) { _ in image }
            }
        }
        sync(player,force:true)
    }

    func sync(_ player:Player,force:Bool = false) {
        guard !handlers.isEmpty, player.playing?.isPublic == true, player.section != .vault else { return }
        let time = player.timeline.position
        guard force || lastPause != player.paused || abs(time-lastTime) >= 10 else { return }
        lastPause = player.paused
        lastTime = time
        fields[MPNowPlayingInfoPropertyElapsedPlaybackTime] = time
        fields[MPNowPlayingInfoPropertyPlaybackRate] = player.paused ? 0.0 : player.speed
        let center = MPNowPlayingInfoCenter.default()
        center.nowPlayingInfo = fields
        center.playbackState = player.paused ? .paused : .playing
    }

    func clear() {
        guard !handlers.isEmpty else { return }
        session = UUID()
        for (command,handler) in handlers {
            command.removeTarget(handler)
            command.isEnabled = false
        }
        handlers.removeAll()
        fields = [:]
        lastPause = nil
        lastTime = -1
        let center = MPNowPlayingInfoCenter.default()
        center.playbackState = .stopped
        center.nowPlayingInfo = nil
    }
}
