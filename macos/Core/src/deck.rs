//! Auto-advance belongs to the audio clock, not the SwiftUI polling timer.
//! Keep one future item. Gapless uses mpv's own playlist. A fade preloads
//! a second, paused client close to the boundary and retires the first one.
use crate::{
    loudness::{self, Mode, Probe},
    mpv::{
        audio::{equalizer_settings, Audio},
        Action,
    },
    paths::AppPaths,
    *,
};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, MutexGuard, Weak},
    time::Duration,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum Transition {
    Off,
    Gapless,
    Fade,
}

#[derive(Clone, Debug, serde::Deserialize)]
struct Plan {
    transition: Transition,
    seconds: u8,
    normalization: Mode,
    next: Option<PathBuf>,
    #[serde(rename = "nextEqualizer")]
    eq: Option<Tone>,
}

#[derive(Clone, Copy, Default, PartialEq, Debug, serde::Deserialize)]
pub(crate) struct Tone {
    pub bands: [f32; 10],
    pub gain: f32,
}
impl Tone {
    pub fn validate(&self) -> AppResult<()> {
        if !(-12.0..=6.).contains(&self.gain)
            || !self.bands.iter().all(|v| (-12.0..=12.).contains(v))
        {
            return Err(AppError::invalid("均衡器增益超出范围"));
        }
        Ok(())
    }
}

struct Next {
    eq: Option<Tone>,
    path: PathBuf,
    probe: Option<Probe>,
    prepared: Option<Audio>,
}
struct Tail {
    audio: Audio,
    length: f64,
}
struct Mixer {
    current: Audio,
    path: PathBuf,
    next: Option<Next>,
    tail: Option<Tail>,
    mode: Transition,
    seconds: f64,
    normalization: Mode,
    probe: Option<Probe>,
    correction: f32,
    bands: [f32; 10],
    preamp: f32,
    volume: f64,
    speed: f64,
    device: String,
    changed: bool,
    revision: u64,
    warning: Option<&'static str>,
}

fn gain(probe: &Option<Probe>) -> f32 {
    probe
        .as_ref()
        .and_then(|v| v.get().copied().flatten())
        .unwrap_or(0.)
}

// mpv's volume slider has a cubic response. Convert equal-power amplitudes
// back to slider values before multiplying by the user's master volume.
fn levels(fraction: f64) -> (f64, f64) {
    let phase = fraction.clamp(0., 1.) * std::f64::consts::FRAC_PI_2;
    (phase.sin().cbrt(), phase.cos().cbrt())
}

impl Mixer {
    fn adjust(&mut self, db: f32) -> AppResult<()> {
        let (_, base) = equalizer_settings(self.bands, self.preamp);
        self.current.gain(base + db)?;
        self.correction = db;
        Ok(())
    }

    fn finish_mix(&mut self) -> AppResult<()> {
        if self.tail.take().is_some() {
            self.current.mix_volume(self.volume)?;
        }
        Ok(())
    }

    fn mix(&mut self) -> AppResult<()> {
        let Some(tail) = &self.tail else {
            return self.current.mix_volume(self.volume);
        };
        let fraction = self.current.position() / tail.length;
        if fraction >= 1. || tail.audio.state() == 6 {
            return self.finish_mix();
        }
        let (incoming, outgoing) = levels(fraction);
        tail.audio.mix_volume(self.volume * outgoing)?;
        self.current.mix_volume(self.volume * incoming)
    }

    fn advance(&mut self, next: Next) {
        self.path = next.path;
        self.probe = next.probe;
        self.changed = true;
        self.revision += 1;
        if self.speed != 1. {
            let _ = self.current.speed(1.);
            self.speed = 1.;
        }
        let correction = gain(&self.probe);
        if let Some(eq) = next.eq {
            if self.mode == Transition::Gapless
                && (self.bands != eq.bands || self.preamp != eq.gain)
                && self
                    .current
                    .equalizer(eq.bands, eq.gain + correction)
                    .is_err()
            {
                self.warning = Some("无法切换本曲均衡器。");
            } else {
                self.bands = eq.bands;
                self.preamp = eq.gain;
            }
        }
        if (self.correction != correction || self.mode == Transition::Fade)
            && self.adjust(correction).is_err()
        {
            self.warning = Some("响度调整失败，本曲使用原始音量。");
        }
    }

    fn check_gapless(&mut self) -> AppResult<()> {
        if self.mode == Transition::Gapless && self.next.is_some() && self.current.advanced() {
            self.current.queue(None)?;
            let next = self.next.take().unwrap();
            self.advance(next);
        }
        Ok(())
    }

    fn configure(&mut self, paths: &AppPaths, plan: Plan) -> AppResult<()> {
        self.check_gapless()?;
        if self.changed {
            return Err(AppError::busy("正在切换歌曲，请稍后重试"));
        }
        let changed_mode = self.normalization != plan.normalization;
        if changed_mode {
            self.normalization = plan.normalization;
            self.probe = loudness::request(paths, &self.path, plan.normalization);
        }
        let path = plan.next.filter(|_| plan.transition != Transition::Off);
        let queued = self.next.as_ref().map(|n| &n.path);
        if self.mode != plan.transition || queued != path.as_ref() {
            if self.mode == Transition::Gapless && queued.is_some() {
                self.current.queue(None)?;
            }
            self.next = None;
            self.revision += 1;
            self.mode = plan.transition;
            if self.mode != Transition::Fade {
                self.finish_mix()?;
            }
            if let Some(path) = path {
                if self.mode == Transition::Gapless {
                    self.current.queue(Some(&path))?;
                }
                self.next = Some(Next {
                    eq: plan.eq,
                    path,
                    probe: None,
                    prepared: None,
                });
            }
        }
        self.seconds = f64::from(plan.seconds);
        if let Some(n) = &mut self.next {
            n.eq = plan.eq;
            if !changed_mode && n.probe.is_some() {
                return Ok(());
            }
            n.probe = if n.path == self.path {
                self.probe.clone()
            } else {
                loudness::request(paths, &n.path, self.normalization)
            };
        }
        Ok(())
    }

    fn tick(&mut self) -> AppResult<Option<(PathBuf, String, u64)>> {
        self.check_gapless()?;
        let target = gain(&self.probe);
        if self.correction != target {
            let step = (target - self.correction).clamp(-0.5, 0.5);
            if self.adjust(self.correction + step).is_err() {
                self.probe = None;
                self.correction = 0.;
                self.warning = Some("当前歌曲无法调整响度。");
            }
        }
        if self.tail.is_some() {
            self.mix()?;
            return Ok(None);
        }
        if self.mode != Transition::Fade || self.next.is_none() || self.current.state() != 3 {
            return Ok(None);
        }
        let duration = self.current.duration();
        let remaining = (duration - self.current.position()) / self.speed;
        let length = self.seconds.min(duration / self.speed / 2.);
        if duration <= 0. || remaining > length + 3. {
            return Ok(None);
        }
        let Some(incoming) = self.next.as_ref().and_then(|n| n.prepared.as_ref()) else {
            return Ok(Some((
                self.next.as_ref().unwrap().path.clone(),
                self.device.clone(),
                self.revision,
            )));
        };
        let length = length.min(incoming.duration() / 2.);
        if remaining > length || remaining < 0.05 {
            return Ok(None);
        }
        let mut next = self.next.take().unwrap();
        let audio = next.prepared.take().unwrap();
        audio.mix_volume(0.)?;
        let tone = next.eq.unwrap_or(Tone {
            bands: self.bands,
            gain: self.preamp,
        });
        audio.equalizer(tone.bands, tone.gain + gain(&next.probe))?;
        audio.pause(false)?;
        let old = std::mem::replace(&mut self.current, audio);
        self.tail = Some(Tail {
            audio: old,
            length: remaining,
        });
        self.advance(next);
        Ok(None)
    }

    fn status(&mut self) -> Value {
        let state = self.current.state();
        let analysis = match self.probe.as_ref().map(|p| p.get()) {
            None => "off",
            Some(None) => "analyzing",
            Some(Some(None)) => "unavailable",
            Some(Some(Some(_))) => "ready",
        };
        let mut status = json!({"time":self.current.position(),"paused":state!=3,"ended":state==6 || state==7,
            "analysis":analysis,"gain":self.correction,"mixing":self.tail.is_some()});
        if let Some(warning) = self.warning.take() {
            status["warning"] = json!(warning);
        }
        if self.changed {
            self.changed = false;
            status["handoff"] = json!({"path":self.path,"duration":self.current.duration(),
                "artist":self.current.tag("artist"),"title":self.current.tag("title")});
        }
        status
    }
}

pub struct Deck(Arc<Mutex<Mixer>>);

impl Deck {
    pub fn open(path: &Path) -> AppResult<Self> {
        let current = Audio::open(path, false, "")?;
        let shared = Arc::new(Mutex::new(Mixer {
            current,
            path: path.to_owned(),
            next: None,
            tail: None,
            mode: Transition::Off,
            seconds: 3.,
            normalization: Mode::Off,
            probe: None,
            correction: 0.,
            bands: [0.; 10],
            preamp: 0.,
            volume: 1.,
            speed: 1.,
            device: String::new(),
            changed: false,
            revision: 0,
            warning: None,
        }));
        let owner = Arc::downgrade(&shared);
        std::thread::Builder::new()
            .name("dao-mixer".into())
            .spawn(move || run(owner))?;
        Ok(Self(shared))
    }
    fn lock(&self) -> AppResult<MutexGuard<'_, Mixer>> {
        self.0.lock().map_err(|_| mpv::failed())
    }
    pub fn uses(&self, path: &Path) -> AppResult<bool> {
        let m = self.lock()?;
        Ok(m.path == path || m.next.as_ref().is_some_and(|n| n.path == path) || m.tail.is_some())
    }
    pub fn metadata(&self) -> AppResult<Value> {
        let m = self.lock()?;
        Ok(json!({"duration":m.current.duration(),"artist":m.current.tag("artist")}))
    }
    pub fn plan(&self, paths: &AppPaths, req: &Value) -> AppResult<()> {
        let plan: Plan = serde_json::from_value(req.clone())?;
        if let Some(eq) = plan.eq {
            eq.validate()?;
        }
        if !(1..=8).contains(&plan.seconds) {
            return Err(AppError::invalid("淡化时长应为 1 至 8 秒"));
        }
        if let Some(path) = &plan.next {
            if !music::music_tracks(paths)?
                .iter()
                .any(|t| t.path == *path && music::available(t))
            {
                self.lock()?.configure(paths, Plan { next: None, ..plan })?;
                return Err(AppError::invalid("下一首已离线，无法提前加载"));
            }
        }
        self.lock()?.configure(paths, plan)
    }
    pub fn equalizer(&self, bands: [f32; 10], gain: f32) -> AppResult<()> {
        let mut m = self.lock()?;
        m.current.equalizer(bands, gain + m.correction)?;
        m.bands = bands;
        m.preamp = gain;
        let db = m.correction;
        m.adjust(db)
    }
    pub fn outputs(&self) -> AppResult<Vec<(String, String)>> {
        Ok(self.lock()?.current.outputs())
    }
    pub fn route(&self, id: &str) -> AppResult<()> {
        let mut m = self.lock()?;
        m.finish_mix()?;
        m.current.route(id)?;
        m.device = id.into();
        m.revision += 1;
        if let Some(n) = &mut m.next {
            n.prepared = None;
        }
        Ok(())
    }
    pub fn repeat_range(&self, range: Option<[f64; 2]>) -> AppResult<()> {
        let mut m = self.lock()?;
        m.finish_mix()?;
        m.current.repeat_range(range)
    }
    pub fn control(&self, action: mpv::Action) -> AppResult<Value> {
        let mut m = self.lock()?;
        m.check_gapless()?;
        match action {
            Action::Pause(p) => {
                m.current.pause(p)?;
                if let Some(tail) = &m.tail {
                    if tail.audio.state() != 6 {
                        tail.audio.pause(p)?;
                    }
                }
            }
            Action::Seek(t) if t.is_finite() && t >= 0. => {
                m.finish_mix()?;
                if m.mode == Transition::Fade
                    && (m.current.duration() - t) / m.speed > m.seconds + 3.
                {
                    m.revision += 1;
                    if let Some(n) = &mut m.next {
                        n.prepared = None;
                    }
                }
                m.current.seek(t)?;
            }
            Action::Volume(v) if (0.0..=1.).contains(&v) => {
                m.volume = v;
                m.mix()?;
            }
            Action::Speed(rate) => {
                m.finish_mix()?;
                m.current.speed(rate)?;
                m.speed = rate;
            }
            Action::Statistics => return Ok(m.current.statistics()),
            Action::Status => (),
            _ => return Err(AppError::invalid("无效的音频操作")),
        }
        Ok(m.status())
    }
}

fn run(owner: Weak<Mutex<Mixer>>) {
    loop {
        let (delay, preload) = {
            let Some(shared) = owner.upgrade() else {
                return;
            };
            let Ok(mut m) = shared.lock() else { return };
            match m.tick() {
                Ok(load) => {
                    let frequent = m.tail.is_some()
                        || m.correction != gain(&m.probe)
                        || m.next.as_ref().is_some_and(|n| n.prepared.is_some());
                    (if frequent { 20 } else { 90 }, load)
                }
                Err(_) => {
                    if m.mode == Transition::Gapless {
                        let _ = m.current.queue(None);
                    }
                    m.next = None;
                    let _ = m.finish_mix();
                    m.warning = Some("自动衔接不可用，将按普通顺序切歌。");
                    (150, None)
                }
            }
        };
        if let Some((path, device, revision)) = preload {
            // Opening a slow external file must never hold the transport lock.
            let opened = Audio::open(&path, false, &device);
            let Some(shared) = owner.upgrade() else {
                return;
            };
            let Ok(mut m) = shared.lock() else { return };
            if revision != m.revision {
                continue;
            }
            match opened {
                Ok(audio) => {
                    if let Some(n) = &mut m.next {
                        n.prepared = Some(audio);
                    }
                }
                Err(_) => {
                    m.next = None;
                    m.warning = Some("下一首预载失败，已保留当前播放。");
                }
            }
        }
        std::thread::sleep(Duration::from_millis(delay));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn equal_power_curve_accounts_for_mpv_volume_scale() {
        for step in 0..=100 {
            let (a, b) = levels(step as f64 / 100.);
            assert!((a.powi(6) + b.powi(6) - 1.).abs() < 1e-6);
        }
        assert_eq!(levels(0.), (0., 1.));
    }

    #[test]
    fn normalization_is_independent_of_eq_and_master_volume() {
        let Some(path) = std::env::var_os("DAOWAVE_GAIN_SAMPLE") else {
            return;
        };
        let temp = tempfile::tempdir().unwrap();
        let paths = AppPaths::new(temp.path().join("app"), PathBuf::from("/usr/bin"));
        let deck = Deck::open(Path::new(&path)).unwrap();
        deck.control(Action::Volume(0.4)).unwrap();
        let mut plan = json!({"transition":"off","normalization":"quick","seconds":3});
        deck.plan(&paths, &plan).unwrap();
        let start = std::time::Instant::now();
        let db = loop {
            let status = deck.control(Action::Status).unwrap();
            if status["gain"].as_f64().unwrap() > 0. {
                break status["gain"].as_f64().unwrap();
            }
            assert!(start.elapsed().as_secs() < 8, "{status}");
            std::thread::sleep(Duration::from_millis(30));
        };
        deck.equalizer([2.; 10], -2.).unwrap();
        {
            let m = deck.lock().unwrap();
            assert!(m.correction as f64 >= db);
            assert_eq!(m.volume, 0.4);
        }
        plan["normalization"] = json!("off");
        deck.plan(&paths, &plan).unwrap();
        for _ in 0..100 {
            if deck.lock().unwrap().correction == 0. {
                break;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        let m = deck.lock().unwrap();
        assert_eq!(m.correction, 0.);
        assert_eq!(m.bands, [2.; 10]);
        assert_eq!(m.preamp, -2.);
        assert_eq!(m.volume, 0.4);
    }

    #[test]
    fn fade_tracks_pause_volume_seek_and_cancellation() {
        let Some(sample) = std::env::var_os("DAOWAVE_TAG_SAMPLE") else {
            return;
        };
        let temp = tempfile::tempdir().unwrap();
        let paths = AppPaths::new(temp.path().join("app"), temp.path().to_owned());
        let next = temp.path().join("next.mp3");
        std::fs::copy(&sample, &next).unwrap();
        let next = music::import(&paths, &next, music::ImportMode::Link)
            .unwrap()
            .path;
        let deck = Deck::open(Path::new(&sample)).unwrap();
        let mut plan = json!({"transition":"fade","normalization":"off","seconds":8,"next":next,
                                    "nextEqualizer":{"bands":[3,2,1,0,0,0,0,0,0,0],"gain":-2}});
        deck.plan(&paths, &plan).unwrap();
        deck.control(Action::Pause(false)).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(8);
        loop {
            let s = deck.control(Action::Status).unwrap();
            if s["handoff"].is_object() {
                assert_eq!(s["handoff"]["path"], json!(next));
                assert_eq!(s["mixing"], true);
                break;
            }
            assert!(std::time::Instant::now() < deadline, "{s}");
            std::thread::sleep(Duration::from_millis(25));
        }
        deck.control(Action::Pause(true)).unwrap();
        deck.control(Action::Volume(0.)).unwrap();
        {
            let m = deck.lock().unwrap();
            assert_eq!(m.current.state(), 4);
            assert_eq!(m.tail.as_ref().unwrap().audio.state(), 4);
            assert_eq!(m.bands[0], 3.);
            assert_eq!(m.preamp, -2.);
            assert_eq!(m.volume, 0.);
        }
        deck.control(Action::Seek(0.2)).unwrap();
        assert!(deck.lock().unwrap().tail.is_none());
        deck.plan(&paths, &plan).unwrap();
        plan["transition"] = json!("off");
        deck.plan(&paths, &plan).unwrap();
        assert!(deck.lock().unwrap().next.is_none());
        plan["seconds"] = json!(9);
        assert!(deck.plan(&paths, &plan).is_err());
    }
}
