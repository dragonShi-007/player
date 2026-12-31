//! Shared peak-limited playback correction for FFmpeg reports.
pub(crate) fn gain_for(report: &str) -> Option<f32> {
    let read = |label: &str| {
        report
            .rsplit_once(label)?
            .1
            .split_whitespace()
            .next()?
            .parse::<f32>()
            .ok()
    };
    if let (Some(lufs), Some(peak)) = (read("Input Integrated:"), read("Input True Peak:")) {
        return Some(if lufs.is_finite() && peak.is_finite() && lufs >= -65. {
            (-16. - lufs).min(-1.5 - peak).clamp(-12., 6.)
        } else {
            0.
        });
    }
    let mean = read("mean_volume:")?;
    let peak = read("max_volume:")?;
    if !mean.is_finite() || !peak.is_finite() || mean < -65. {
        return Some(0.);
    }
    Some((-19. - mean).min(-1. - peak).clamp(-12., 6.))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gain_limits_and_headroom() {
        assert_eq!(
            gain_for("Input Integrated: -25 LUFS\nInput True Peak: -4 dBTP"),
            Some(2.5)
        );
        assert_eq!(gain_for("mean_volume: -29 dB\nmax_volume: -3 dB"), Some(2.));
        assert_eq!(gain_for("mean_volume: -8 dB\nmax_volume: 0 dB"), Some(-11.));
        assert_eq!(
            gain_for("mean_volume: -91 dB\nmax_volume: -91 dB"),
            Some(0.)
        );
    }
}
