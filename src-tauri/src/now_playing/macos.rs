use super::{Remote, Status};
use block2::RcBlock;
use objc2::{rc::Retained, runtime::AnyObject, AnyThread};
use objc2_app_kit::NSImage;
use objc2_foundation::{NSArray, NSData, NSMutableDictionary, NSNumber, NSString};
use objc2_media_player::*;
use std::ptr::NonNull;

pub struct Session {
    handlers: Vec<(Retained<MPRemoteCommand>, Retained<AnyObject>)>,
    info: Retained<NSMutableDictionary<NSString, AnyObject>>,
}

impl Session {
    fn bind(&mut self, command: Retained<MPRemoteCommand>, action: &'static str, remote: Remote) {
        let callback = RcBlock::new(move |event: NonNull<MPRemoteCommandEvent>| {
            let position = if action == "seek" {
                // The event is borrowed for the duration of this callback.
                let event = unsafe { event.as_ref() };
                let Some(change) = event.downcast_ref::<MPChangePlaybackPositionCommandEvent>()
                else {
                    return MPRemoteCommandHandlerStatus::CommandFailed;
                };
                Some(unsafe { change.positionTime() })
            } else {
                None
            };
            if remote.send(action, position) {
                MPRemoteCommandHandlerStatus::Success
            } else {
                MPRemoteCommandHandlerStatus::CommandFailed
            }
        });
        // MediaPlayer copies the block. Keep its registration token for removal.
        unsafe {
            let token = command.addTargetWithHandler(&callback);
            command.setEnabled(true);
            self.handlers.push((command, token));
        }
    }

    pub fn open(remote: Remote, state: &Status) -> Result<Self, String> {
        let mut session = Self {
            handlers: Vec::new(),
            info: NSMutableDictionary::new(),
        };
        // All registrations and MPNowPlaying mutations run on the app main thread.
        unsafe {
            let center = MPRemoteCommandCenter::sharedCommandCenter();
            session.bind(center.playCommand(), "play", remote.clone());
            session.bind(center.pauseCommand(), "pause", remote.clone());
            session.bind(center.togglePlayPauseCommand(), "toggle", remote.clone());
            session.bind(center.stopCommand(), "stop", remote.clone());
            session.bind(
                center.changePlaybackPositionCommand().into_super(),
                "seek",
                remote.clone(),
            );
            if state.audio {
                session.bind(center.previousTrackCommand(), "previous", remote.clone());
                session.bind(center.nextTrackCommand(), "next", remote);
            } else {
                let intervals = NSArray::from_retained_slice(&[NSNumber::new_f64(5.)]);
                for (command, action) in [
                    (center.skipBackwardCommand(), "back"),
                    (center.skipForwardCommand(), "forward"),
                ] {
                    command.setPreferredIntervals(&intervals);
                    session.bind(command.into_super(), action, remote.clone());
                }
            }
        }
        Ok(session)
    }

    pub fn update(&mut self, state: &Status) -> Result<(), String> {
        let info = &self.info;
        // The dictionary owns its values. The artwork block keeps its immutable
        // thumbnail alive as long as the system can request the image.
        unsafe {
            if let Some(meta) = &state.metadata {
                info.removeAllObjects();
                info.insert(MPMediaItemPropertyTitle, &NSString::from_str(&meta.title));
                info.insert(MPMediaItemPropertyArtist, &NSString::from_str(&meta.artist));
                info.insert(
                    MPMediaItemPropertyAlbumTitle,
                    &NSString::from_str(&meta.album),
                );
                let kind = if state.audio {
                    MPNowPlayingInfoMediaType::Audio
                } else {
                    MPNowPlayingInfoMediaType::Video
                };
                info.insert(
                    MPNowPlayingInfoPropertyMediaType,
                    &NSNumber::new_usize(kind.0),
                );
                if let Some(image) = meta.cover().and_then(|bytes| {
                    NSImage::initWithData(NSImage::alloc(), &NSData::from_vec(bytes))
                }) {
                    let size = image.size();
                    let request = RcBlock::new(move |_| NonNull::from(&*image));
                    let artwork = MPMediaItemArtwork::initWithBoundsSize_requestHandler(
                        MPMediaItemArtwork::alloc(),
                        size,
                        &request,
                    );
                    info.insert(MPMediaItemPropertyArtwork, &artwork);
                }
            }
            info.insert(
                MPMediaItemPropertyPlaybackDuration,
                &NSNumber::new_f64(state.duration),
            );
            info.insert(
                MPNowPlayingInfoPropertyElapsedPlaybackTime,
                &NSNumber::new_f64(state.position),
            );
            info.insert(
                MPNowPlayingInfoPropertyPlaybackRate,
                &NSNumber::new_f64(if state.playing { state.rate } else { 0. }),
            );
            let center = MPNowPlayingInfoCenter::defaultCenter();
            center.setNowPlayingInfo(Some(info));
            center.setPlaybackState(if state.playing {
                MPNowPlayingPlaybackState::Playing
            } else {
                MPNowPlayingPlaybackState::Paused
            });
        }
        Ok(())
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // Only detach handlers owned by this session, never WebKit's targets.
        unsafe {
            for (command, token) in self.handlers.drain(..) {
                command.removeTarget(Some(&token));
                command.setEnabled(false);
            }
            let center = MPNowPlayingInfoCenter::defaultCenter();
            center.setPlaybackState(MPNowPlayingPlaybackState::Stopped);
            center.setNowPlayingInfo(None);
        }
    }
}
