//! ffmpeg `-progress pipe:1` output: `key=value` lines, one block per update.

/// Fraction done (0..=1) from a progress line, given the media duration.
/// `progress=end` means done; lines without timing information give `None`.
#[must_use]
pub fn fraction(line: &str, duration_ms: i64) -> Option<f32> {
    let (key, value) = line.trim().split_once('=')?;
    match key {
        "progress" if value == "end" => Some(1.0),
        // ffmpeg reports microseconds in both keys (out_time_ms is misnamed).
        "out_time_us" | "out_time_ms" if duration_ms > 0 => {
            let micros: i64 = value.parse().ok()?;
            #[allow(clippy::cast_precision_loss)]
            let fraction = micros as f64 / (duration_ms as f64 * 1000.0);
            #[allow(clippy::cast_possible_truncation)]
            Some(fraction.clamp(0.0, 1.0) as f32)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_progress_lines() {
        assert_eq!(fraction("out_time_us=1000000", 4000), Some(0.25));
        assert_eq!(fraction("out_time_ms=2000000\n", 4000), Some(0.5));
        assert_eq!(fraction("out_time_us=9000000", 4000), Some(1.0), "clamped");
        assert_eq!(fraction("out_time_us=N/A", 4000), None);
        assert_eq!(fraction("progress=continue", 4000), None);
        assert_eq!(fraction("progress=end", 4000), Some(1.0));
        assert_eq!(fraction("frame=10", 4000), None);
        assert_eq!(fraction("out_time_us=100", 0), None, "unknown duration");
    }
}
