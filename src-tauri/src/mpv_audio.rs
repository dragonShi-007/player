//! Audio-only clients share the same dynamic API as video. A paused, silent
//! client reads tags without opening another hardware output.
use super::*;

pub struct Audio(Handle);
impl Audio {
    pub fn new(silent: bool) -> AppResult<Self> {
        Ok(Self(Handle::new(false, silent)?))
    }
    pub fn open(path: &Path, silent: bool, device: &str) -> AppResult<Self> {
        if !path.is_absolute() || !path.is_file() {
            return Err(failed());
        }
        let player = Self::new(silent)?;
        if !device.is_empty() {
            player.route(device)?;
        }
        player
            .0
            .command(&["loadfile", path.to_str().ok_or_else(failed)?, "replace"])?;
        let deadline = Instant::now() + Duration::from_secs(10);
        while player.0.wait(0.1)? != 21 {
            if Instant::now() > deadline {
                return Err(AppError::unavailable("libmpv 等待音频解码超时"));
            }
        }
        if player.0.get("audio-codec").is_empty() {
            return Err(AppError::unavailable("libmpv 未找到可解码的音轨"));
        }
        Ok(player)
    }
    pub fn tag(&self, key: &str) -> Option<String> {
        let value = self.0.get(&format!("metadata/by-key/{key}"));
        let text = value.trim();
        (!text.is_empty()).then(|| text.chars().take(2048).collect())
    }
    pub fn duration(&self) -> f64 {
        self.0.number("duration").max(0.)
    }
    pub fn position(&self) -> f64 {
        self.0.number("time-pos").max(0.)
    }
    pub fn state(&self) -> i32 {
        if self.0.get("idle-active") == "yes" {
            7
        } else if self.0.get("eof-reached") == "yes" {
            6
        } else if self.0.get("pause") == "yes" {
            4
        } else {
            3
        }
    }
    pub fn pause(&self, paused: bool) -> AppResult<()> {
        if !paused && self.state() == 6 {
            self.seek(0.)?;
        }
        self.0
            .command(&["set", "pause", if paused { "yes" } else { "no" }])
    }
    pub fn seek(&self, seconds: f64) -> AppResult<()> {
        self.0
            .command(&["seek", &seconds.to_string(), "absolute+exact"])
    }
    pub fn speed(&self, speed: f64) -> AppResult<()> {
        if !(0.5..=3.).contains(&speed) {
            return Err(AppError::invalid("请使用 0.5 至 3 倍速"));
        }
        self.0.command(&["set", "speed", &speed.to_string()])
    }
    pub fn statistics(&self) -> Value {
        self.0.statistics()
    }
    pub fn repeat_range(&self, range: Option<[f64; 2]>) -> AppResult<()> {
        self.0.repeat_range(range)
    }
    pub fn volume(&self, level: i32) -> AppResult<()> {
        self.0
            .command(&["set", "volume", &level.clamp(0, 100).to_string()])
    }
    pub fn mix_volume(&self, level: f64) -> AppResult<()> {
        self.0
            .command(&["set", "volume", &(100. * level.clamp(0., 1.)).to_string()])
    }
    pub fn gain(&self, db: f32) -> AppResult<()> {
        self.0.command(&[
            "set",
            "replaygain-fallback",
            &db.clamp(-32., 6.).to_string(),
        ])
    }
    pub fn outputs(&self) -> Vec<(String, String)> {
        (0..(self.0.number("audio-device-list/count") as usize).min(512))
            .filter_map(|i| {
                let name = self.0.get(&format!("audio-device-list/{i}/name"));
                if name.is_empty() || name == "auto" {
                    return None;
                }
                Some((
                    name,
                    self.0.get(&format!("audio-device-list/{i}/description")),
                ))
            })
            .collect()
    }
    pub fn route(&self, device: &str) -> AppResult<()> {
        self.0.command(&[
            "set",
            "audio-device",
            if device.is_empty() { "auto" } else { device },
        ])
    }
    pub fn equalizer(&self, bands: [f32; 10], gain: f32) -> AppResult<()> {
        let (filter, db) = equalizer_settings(bands, gain);
        self.0.command(&["af", "set", &filter])?;
        // With tag-based ReplayGain disabled, mpv applies this dB adjustment
        // independently of the volume slider and the crossfade mixer. The
        // bundled macOS libavfilter has equalizer but no volume filter.
        self.gain(db)
    }
    // Keep just the playing and next item. libmpv owns the sample boundary,
    // including when the UI is minimized and its timers are throttled.
    pub fn queue(&self, path: Option<&Path>) -> AppResult<()> {
        self.0.command(&["playlist-clear"])?;
        if let Some(path) = path {
            self.0
                .command(&["loadfile", path.to_str().ok_or_else(failed)?, "append"])?;
        }
        Ok(())
    }
    pub fn advanced(&self) -> bool {
        self.0.number("playlist-pos") >= 1. && !self.0.get("audio-codec").is_empty()
    }
}

pub(crate) fn equalizer_settings(bands: [f32; 10], gain: f32) -> (String, f32) {
    let headroom = bands.iter().copied().fold(0_f32, f32::max);
    let mut graph = vec![];
    for (frequency, value) in [60, 170, 310, 600, 1000, 3000, 6000, 12000, 14000, 16000]
        .into_iter()
        .zip(bands)
    {
        if value != 0. {
            graph.push(format!("equalizer=f={frequency}:t=q:w=1:g={value}"));
        }
    }
    let filter = if graph.is_empty() {
        String::new()
    } else {
        format!("lavfi=[{}]", graph.join(","))
    };
    (filter, (gain - headroom).max(-20.))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn equalizer_separates_gain_from_the_bundled_filter_graph() {
        let (graph, db) = equalizer_settings([1.; 10], 0.);
        assert_eq!(graph.matches("equalizer=").count(), 10);
        assert!(!graph.contains("volume="));
        assert_eq!(db, -1.);
        assert_eq!(equalizer_settings([0.; 10], 6.), (String::new(), 6.));
        assert_eq!(equalizer_settings([12.; 10], -12.).1, -20.);
        assert_eq!(equalizer_settings([-4.; 10], -3.).1, -3.);
    }

    #[test]
    fn audio_eq_seek_and_native_queue() {
        if std::env::var_os("DAOWAVE_MPV_LIBRARY").is_none() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("歌曲 #100%.wav");
        let mut wav=b"RIFF\x64\x1f\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x40\x1f\0\0\x01\0\x08\0data\x40\x1f\0\0".to_vec();
        wav.resize(8044, 128);
        std::fs::write(&path, wav).unwrap();
        let a = Audio::open(&path, true, "").unwrap();
        assert_eq!(a.state(), 4);
        assert!((a.duration() - 1.).abs() < 0.05);
        a.volume(45).unwrap();
        assert_eq!(a.0.number("volume"), 45.);
        a.equalizer([2.; 10], -1.).unwrap();
        assert!(a.0.get("af").contains("equalizer"));
        assert_eq!(a.0.number("replaygain-fallback"), -3.);
        assert_eq!(a.0.number("volume"), 45.);
        a.equalizer([0.; 10], 4.).unwrap();
        assert_eq!(a.0.number("replaygain-fallback"), 4.);
        assert!(a.0.get("af").is_empty());
        a.equalizer([0.; 10], 0.).unwrap();
        assert_eq!(a.0.number("replaygain-fallback"), 0.);
        assert!(a.0.get("af").is_empty());
        a.queue(Some(&path)).unwrap();
        a.queue(None).unwrap();
        assert_eq!(a.0.number("playlist-count"), 1.);
        a.queue(Some(&path)).unwrap();
        a.seek(0.3).unwrap();
        a.pause(false).unwrap();
        let start = Instant::now();
        while !a.advanced() && start.elapsed() < Duration::from_secs(4) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(a.advanced());
        a.queue(None).unwrap();
        assert!(!a.advanced());
        assert_eq!(a.0.number("playlist-count"), 1.);
    }
}
