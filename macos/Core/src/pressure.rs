// Drop counters are cumulative per decoder. Ignore seek/preroll, and wait
// for a quiet period before restoring the normal video inference budget.
use std::time::{Duration, Instant};
#[derive(Default)]
pub struct Pressure {
    window: Option<(Instant, u64)>,
    hold: Option<Instant>,
}
impl Pressure {
    pub fn sample(&mut self, now: Instant, drops: u64, seeking: bool) -> bool {
        if seeking {
            self.window = None;
        } else if let Some((start, base)) = self.window {
            let elapsed = now.duration_since(start);
            if drops < base || elapsed > Duration::from_secs(3) {
                self.window = Some((now, drops));
            } else if elapsed >= Duration::from_secs(1) {
                if drops - base >= 3 {
                    self.hold = Some(now + Duration::from_secs(10));
                }
                self.window = Some((now, drops));
            }
        } else {
            self.window = Some((now, drops));
        }
        self.hold.is_some_and(|until| now < until)
    }
}
#[test]
fn bursts_hold_and_seek_does_not_trigger() {
    let mut p = Pressure::default();
    let start = Instant::now();
    let mut sample = |t, n, seek| p.sample(start + Duration::from_secs(t), n, seek);
    assert!(!sample(0, 7, false));
    assert!(!sample(1, 21, true));
    assert!(!sample(2, 23, false));
    assert!(!sample(3, 24, false));
    assert!(sample(4, 28, false));
    assert!(sample(9, 28, false));
    assert!(!sample(14, 28, false));
    assert!(!sample(15, 1, false));
}
