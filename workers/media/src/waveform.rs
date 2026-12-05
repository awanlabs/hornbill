//! Waveform peaks from 16-bit mono PCM, in the BBC audiowaveform JSON format
//! (<https://github.com/bbc/audiowaveform/blob/master/doc/DataFormat.md>),
//! which peaks.js reads directly and is easy to feed to wavesurfer.js.

use serde::Serialize;

use crate::commands::WAVEFORM_SAMPLE_RATE;

/// 50 peaks per second at 8 kHz.
pub const SAMPLES_PER_PEAK: usize = 160;

/// Accumulates little-endian i16 samples into (min, max) pairs per bucket,
/// scaled to 8 bits. Feed it stdout chunks of any size.
#[derive(Debug)]
pub struct Peaks {
    samples_per_peak: usize,
    in_bucket: usize,
    min: i16,
    max: i16,
    data: Vec<i8>,
    /// Half of a sample split across two chunks.
    pending_byte: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Waveform {
    pub version: u8,
    pub channels: u8,
    pub sample_rate: u32,
    pub samples_per_pixel: usize,
    pub bits: u8,
    /// Number of (min, max) pairs.
    pub length: usize,
    /// Interleaved min, max values.
    pub data: Vec<i8>,
}

impl Default for Peaks {
    fn default() -> Self {
        Self::new(SAMPLES_PER_PEAK)
    }
}

impl Peaks {
    #[must_use]
    pub fn new(samples_per_peak: usize) -> Self {
        Self {
            samples_per_peak: samples_per_peak.max(1),
            in_bucket: 0,
            min: i16::MAX,
            max: i16::MIN,
            data: Vec::new(),
            pending_byte: None,
        }
    }

    pub fn push_bytes(&mut self, mut bytes: &[u8]) {
        if let (Some(low), Some((&high, rest))) = (self.pending_byte.take(), bytes.split_first()) {
            self.push_sample(i16::from_le_bytes([low, high]));
            bytes = rest;
        }
        let (pairs, remainder) = bytes.as_chunks::<2>();
        for pair in pairs {
            self.push_sample(i16::from_le_bytes(*pair));
        }
        self.pending_byte = remainder.first().copied();
    }

    fn push_sample(&mut self, sample: i16) {
        self.min = self.min.min(sample);
        self.max = self.max.max(sample);
        self.in_bucket += 1;
        if self.in_bucket == self.samples_per_peak {
            self.flush_bucket();
        }
    }

    fn flush_bucket(&mut self) {
        if self.in_bucket == 0 {
            return;
        }
        self.data.push(to_8bit(self.min));
        self.data.push(to_8bit(self.max));
        self.in_bucket = 0;
        self.min = i16::MAX;
        self.max = i16::MIN;
    }

    #[must_use]
    pub fn finish(mut self) -> Waveform {
        self.flush_bucket();
        Waveform {
            version: 2,
            channels: 1,
            sample_rate: WAVEFORM_SAMPLE_RATE,
            samples_per_pixel: self.samples_per_peak,
            bits: 8,
            length: self.data.len() / 2,
            data: self.data,
        }
    }
}

fn to_8bit(sample: i16) -> i8 {
    // Arithmetic shift keeps the sign: -32768 → -128, 32767 → 127.
    i8::try_from(sample >> 8).unwrap_or(if sample < 0 { i8::MIN } else { i8::MAX })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn le(samples: &[i16]) -> Vec<u8> {
        samples.iter().flat_map(|s| s.to_le_bytes()).collect()
    }

    #[test]
    fn buckets_min_and_max_scaled_to_8_bits() {
        let mut peaks = Peaks::new(4);
        peaks.push_bytes(&le(&[0, 32767, -32768, 256, /* bucket 2 */ 512, -512]));
        let waveform = peaks.finish();
        assert_eq!(waveform.data, vec![-128, 127, -2, 2]);
        assert_eq!(waveform.length, 2, "partial last bucket is kept");
        assert_eq!(
            (waveform.version, waveform.bits, waveform.channels),
            (2, 8, 1)
        );
    }

    #[test]
    fn samples_split_across_chunks() {
        let bytes = le(&[1000, -1000, 2000, -2000]);
        let mut whole = Peaks::new(2);
        whole.push_bytes(&bytes);
        let mut split = Peaks::new(2);
        for chunk in [&bytes[..1], &bytes[1..5], &bytes[5..]] {
            split.push_bytes(chunk);
        }
        assert_eq!(split.finish(), whole.finish());
    }

    #[test]
    fn serialises_in_audiowaveform_format() {
        let mut peaks = Peaks::new(SAMPLES_PER_PEAK);
        peaks.push_bytes(&le(&[100; SAMPLES_PER_PEAK]));
        let json = serde_json::to_value(peaks.finish()).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "version": 2, "channels": 1, "sample_rate": 8000,
                "samples_per_pixel": 160, "bits": 8, "length": 1, "data": [0, 0]
            })
        );
    }
}
