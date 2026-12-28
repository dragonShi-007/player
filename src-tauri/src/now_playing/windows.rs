use super::{Remote, Status};
use tauri::Manager;
use windows::{
    core::{factory, Result, HSTRING},
    Foundation::{TimeSpan, TypedEventHandler},
    Media::{
        MediaPlaybackStatus, MediaPlaybackType, PlaybackPositionChangeRequestedEventArgs,
        SystemMediaTransportControls as Controls, SystemMediaTransportControlsButton as Button,
        SystemMediaTransportControlsButtonPressedEventArgs as ButtonArgs,
        SystemMediaTransportControlsTimelineProperties as Timeline,
    },
    Storage::Streams::{IRandomAccessStream, RandomAccessStreamReference},
    Win32::{
        System::WinRT::{
            CreateRandomAccessStreamOverStream, ISystemMediaTransportControlsInterop, BSOS_DEFAULT,
        },
        UI::Shell::SHCreateMemStream,
    },
};

pub struct Session {
    controls: Controls,
    buttons: Option<i64>,
    seek: Option<i64>,
}

fn span(seconds: f64) -> TimeSpan {
    TimeSpan {
        Duration: (seconds * 10_000_000.).round() as i64,
    }
}

fn image(bytes: &[u8]) -> Option<RandomAccessStreamReference> {
    // The shell copies the supplied bytes into a memory stream.
    let stream = unsafe { SHCreateMemStream(Some(bytes)) }?;
    let random: IRandomAccessStream =
        unsafe { CreateRandomAccessStreamOverStream(&stream, BSOS_DEFAULT) }.ok()?;
    RandomAccessStreamReference::CreateFromStream(&random).ok()
}

impl Session {
    pub fn open(remote: Remote, state: &Status) -> Result<Self> {
        let window = remote
            .app
            .get_webview_window("main")
            .ok_or_else(windows::core::Error::empty)?;
        let hwnd = window.hwnd().map_err(|_| windows::core::Error::empty())?;
        let interop = factory::<Controls, ISystemMediaTransportControlsInterop>()?;
        // This is the live top-level window owned by the calling UI thread.
        let controls: Controls = unsafe { interop.GetForWindow(hwnd)? };
        let mut session = Self {
            controls,
            buttons: None,
            seek: None,
        };
        let c = &session.controls;
        c.SetIsPlayEnabled(true)?;
        c.SetIsPauseEnabled(true)?;
        c.SetIsStopEnabled(true)?;
        c.SetIsNextEnabled(state.audio)?;
        c.SetIsPreviousEnabled(state.audio)?;
        c.SetIsFastForwardEnabled(!state.audio)?;
        c.SetIsRewindEnabled(!state.audio)?;
        let keys = remote.clone();
        session.buttons = Some(c.ButtonPressed(
            &TypedEventHandler::<Controls, ButtonArgs>::new(move |_, event| {
                let Some(event) = event.as_ref() else {
                    return Ok(());
                };
                let action = match event.Button()? {
                    Button::Play => "play",
                    Button::Pause => "pause",
                    Button::Stop => "stop",
                    Button::Next => "next",
                    Button::Previous => "previous",
                    Button::FastForward => "forward",
                    Button::Rewind => "back",
                    _ => return Ok(()),
                };
                keys.send(action, None);
                Ok(())
            }),
        )?);
        session.seek =
            Some(c.PlaybackPositionChangeRequested(&TypedEventHandler::<
                Controls,
                PlaybackPositionChangeRequestedEventArgs,
            >::new(move |_, event| {
                if let Some(event) = event.as_ref() {
                    remote.send(
                        "seek",
                        Some(event.RequestedPlaybackPosition()?.Duration as f64 / 10_000_000.),
                    );
                }
                Ok(())
            }))?);
        c.SetIsEnabled(true)?;
        Ok(session)
    }

    pub fn update(&mut self, state: &Status) -> Result<()> {
        let c = &self.controls;
        if let Some(meta) = &state.metadata {
            let display = c.DisplayUpdater()?;
            display.ClearAll()?;
            if state.audio {
                display.SetType(MediaPlaybackType::Music)?;
                let music = display.MusicProperties()?;
                music.SetTitle(&HSTRING::from(&meta.title))?;
                music.SetArtist(&HSTRING::from(&meta.artist))?;
                music.SetAlbumTitle(&HSTRING::from(&meta.album))?;
            } else {
                display.SetType(MediaPlaybackType::Video)?;
                display
                    .VideoProperties()?
                    .SetTitle(&HSTRING::from(&meta.title))?;
            }
            if let Some(cover) = meta.cover().and_then(|data| image(&data)) {
                let _ = display.SetThumbnail(&cover);
            }
            display.Update()?;
        }
        c.SetPlaybackStatus(if state.playing {
            MediaPlaybackStatus::Playing
        } else {
            MediaPlaybackStatus::Paused
        })?;
        c.SetPlaybackRate(state.rate)?;
        let timeline = Timeline::new()?;
        timeline.SetStartTime(span(0.))?;
        timeline.SetMinSeekTime(span(0.))?;
        timeline.SetEndTime(span(state.duration))?;
        timeline.SetMaxSeekTime(span(state.duration))?;
        timeline.SetPosition(span(state.position))?;
        c.UpdateTimelineProperties(&timeline)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let c = &self.controls;
        if let Some(token) = self.buttons {
            let _ = c.RemoveButtonPressed(token);
        }
        if let Some(token) = self.seek {
            let _ = c.RemovePlaybackPositionChangeRequested(token);
        }
        let _ = c.SetPlaybackStatus(MediaPlaybackStatus::Closed);
        let _ = c.SetIsEnabled(false);
        if let Ok(display) = c.DisplayUpdater() {
            let _ = display.ClearAll();
            let _ = display.Update();
        }
    }
}
