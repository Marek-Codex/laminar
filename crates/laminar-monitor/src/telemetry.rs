//! Frame-time telemetry tracker, 8-channel audio meter bank, and aspect-ratio fitting math.

use std::collections::VecDeque;

const SPARKLINE_LEN: usize = 60;
const MAX_METER_CHANNELS: usize = 8;
const MIN_DB: f32 = -60.0;

pub const CHANNEL_LABELS: [&str; MAX_METER_CHANNELS] =
    ["L", "R", "C", "LFE", "SL", "SR", "BL", "BR"];

/// Tracks rolling frame-interval timings (ms) and produces FPS, average, P99, and sparkline data.
#[derive(Debug, Clone)]
pub struct TelemetryTracker {
    intervals_ms: VecDeque<f64>,
    sparkline_buf: Vec<f64>,
    last_frame_ns: Option<u64>,
    total_frames: u64,
}

impl Default for TelemetryTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl TelemetryTracker {
    pub fn new() -> Self {
        Self {
            intervals_ms: VecDeque::with_capacity(SPARKLINE_LEN),
            sparkline_buf: Vec::with_capacity(SPARKLINE_LEN),
            last_frame_ns: None,
            total_frames: 0,
        }
    }

    pub fn reset(&mut self) {
        self.intervals_ms.clear();
        self.sparkline_buf.clear();
        self.last_frame_ns = None;
        self.total_frames = 0;
    }

    pub fn record_frame(&mut self, now_ns: u64) {
        self.total_frames = self.total_frames.saturating_add(1);
        if let Some(prev) = self.last_frame_ns {
            if now_ns > prev {
                let dt_ms = (now_ns - prev) as f64 / 1_000_000.0;
                if dt_ms > 0.05 && dt_ms < 2_000.0 {
                    if self.intervals_ms.len() >= SPARKLINE_LEN {
                        self.intervals_ms.pop_front();
                    }
                    self.intervals_ms.push_back(dt_ms);
                    self.sparkline_buf.clear();
                    self.sparkline_buf.extend(self.intervals_ms.iter().copied());
                }
            }
        }
        self.last_frame_ns = Some(now_ns);
    }

    pub fn total_frames(&self) -> u64 {
        self.total_frames
    }

    pub fn avg_ms(&self) -> f64 {
        if self.intervals_ms.is_empty() {
            return 0.0;
        }
        let sum: f64 = self.intervals_ms.iter().sum();
        sum / self.intervals_ms.len() as f64
    }

    pub fn fps(&self) -> f64 {
        let avg = self.avg_ms();
        if avg > 0.001 {
            1000.0 / avg
        } else {
            0.0
        }
    }

    pub fn p99_ms(&self) -> f64 {
        if self.intervals_ms.is_empty() {
            return 0.0;
        }
        let mut sorted: Vec<f64> = self.intervals_ms.iter().copied().collect();
        sorted.sort_by(|a, b| a.total_cmp(b));
        let idx = ((sorted.len() - 1) * 99) / 100;
        sorted[idx]
    }

    pub fn sparkline(&self) -> &[f64] {
        &self.sparkline_buf
    }
}

/// Converts linear amplitude to normalized `[0.0, 1.0]` meter scale (`-60 dBFS` .. `0 dBFS`).
pub fn amp_to_norm(amp: f32) -> f32 {
    if !amp.is_finite() || amp <= 1e-6 {
        return 0.0;
    }
    let db = 20.0 * amp.log10();
    ((db - MIN_DB) / -MIN_DB).clamp(0.0, 1.0)
}

/// Converts linear amplitude to dBFS clamped to `[-60.0, 0.0]`.
pub fn amp_to_db(amp: f32) -> f32 {
    if !amp.is_finite() || amp <= 1e-6 {
        return MIN_DB;
    }
    (20.0 * amp.log10()).clamp(MIN_DB, 0.0)
}

/// Human-readable speaker layout label for 1–8 channel counts.
pub fn channel_layout_label(channels: u32) -> &'static str {
    match channels {
        1 => "Mono",
        2 => "Stereo",
        3 => "2.1",
        4 => "4.0",
        5 => "4.1",
        6 => "5.1",
        8 => "7.1",
        _ => "Multi",
    }
}

/// Tracks smoothed RMS, instantaneous peak, and peak-hold levels across up to 8 PCM channels.
#[derive(Debug, Clone)]
pub struct AudioMeterBank {
    channels: u32,
    sample_rate: u32,
    rms_norm: [f32; MAX_METER_CHANNELS],
    peak_norm: [f32; MAX_METER_CHANNELS],
    hold_norm: [f32; MAX_METER_CHANNELS],
    peak_db: [f32; MAX_METER_CHANNELS],
    hold_timer: [f32; MAX_METER_CHANNELS],
    active_timer: f32,
}

impl Default for AudioMeterBank {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioMeterBank {
    pub fn new() -> Self {
        Self {
            channels: 0,
            sample_rate: 0,
            rms_norm: [0.0; MAX_METER_CHANNELS],
            peak_norm: [0.0; MAX_METER_CHANNELS],
            hold_norm: [0.0; MAX_METER_CHANNELS],
            peak_db: [MIN_DB; MAX_METER_CHANNELS],
            hold_timer: [0.0; MAX_METER_CHANNELS],
            active_timer: 0.0,
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    pub fn push_interleaved(&mut self, samples: &[f32], channels: u32, sample_rate: u32) {
        let ch_count = (channels as usize).clamp(1, MAX_METER_CHANNELS);
        let frames = samples.len() / ch_count;
        if frames == 0 {
            return;
        }
        self.channels = ch_count as u32;
        self.sample_rate = sample_rate;
        self.active_timer = 1.5;

        let mut sum_sq = [0.0f64; MAX_METER_CHANNELS];
        let mut peaks = [0.0f32; MAX_METER_CHANNELS];

        for frame in samples.chunks_exact(ch_count) {
            for (c, &s) in frame.iter().enumerate() {
                if s.is_finite() {
                    let a = s.abs();
                    if a > peaks[c] {
                        peaks[c] = a;
                    }
                    sum_sq[c] += (s as f64) * (s as f64);
                }
            }
        }

        for c in 0..ch_count {
            let rms = (sum_sq[c] / frames as f64).sqrt() as f32;
            let rn = amp_to_norm(rms);
            let pn = amp_to_norm(peaks[c]);
            let db = amp_to_db(peaks[c]);

            self.rms_norm[c] = if rn > self.rms_norm[c] {
                rn
            } else {
                self.rms_norm[c] * 0.72 + rn * 0.28
            };
            self.peak_norm[c] = pn.max(self.peak_norm[c] * 0.78);
            self.peak_db[c] = db;

            if pn >= self.hold_norm[c] {
                self.hold_norm[c] = pn;
                self.hold_timer[c] = 1.1;
            }
        }
    }

    pub fn decay_frame(&mut self, dt_sec: f32) {
        let dt = dt_sec.clamp(0.0, 0.25);
        if self.active_timer > 0.0 {
            self.active_timer = (self.active_timer - dt).max(0.0);
        }
        let fast_drop = (dt * 1.4).min(1.0);
        let hold_drop = (dt * 0.55).min(1.0);
        for c in 0..MAX_METER_CHANNELS {
            self.rms_norm[c] = (self.rms_norm[c] - fast_drop * 0.45).max(0.0);
            self.peak_norm[c] = (self.peak_norm[c] - fast_drop * 0.55).max(0.0);
            if self.hold_timer[c] > 0.0 {
                self.hold_timer[c] = (self.hold_timer[c] - dt).max(0.0);
            } else {
                self.hold_norm[c] = (self.hold_norm[c] - hold_drop).max(0.0);
            }
            if self.peak_norm[c] <= 0.001 {
                self.peak_db[c] = MIN_DB;
            }
        }
    }

    pub fn is_active(&self) -> bool {
        self.channels > 0 && self.active_timer > 0.0
    }

    pub fn channel_count(&self) -> u32 {
        self.channels
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn rms_norm(&self, ch: usize) -> f32 {
        self.rms_norm.get(ch).copied().unwrap_or(0.0)
    }

    pub fn peak_norm(&self, ch: usize) -> f32 {
        self.peak_norm.get(ch).copied().unwrap_or(0.0)
    }

    pub fn hold_norm(&self, ch: usize) -> f32 {
        self.hold_norm.get(ch).copied().unwrap_or(0.0)
    }

    pub fn peak_db(&self, ch: usize) -> f32 {
        self.peak_db.get(ch).copied().unwrap_or(MIN_DB)
    }
}

/// Computes normalized NDC bounds `(x0, y0, x1, y1)` inside `[-1, 1]` that fit
/// `src_w × src_h` into `view_w × view_h` without stretching.
pub fn fit_aspect_rect(view_w: u32, view_h: u32, src_w: u32, src_h: u32) -> (f32, f32, f32, f32) {
    if view_w == 0 || view_h == 0 || src_w == 0 || src_h == 0 {
        return (-1.0, -1.0, 1.0, 1.0);
    }
    let view_aspect = view_w as f32 / view_h as f32;
    let src_aspect = src_w as f32 / src_h as f32;
    if src_aspect > view_aspect {
        // Wider than viewport -> letterbox top/bottom
        let scale_y = view_aspect / src_aspect;
        (-1.0, -scale_y, 1.0, scale_y)
    } else {
        // Taller than viewport -> pillarbox left/right
        let scale_x = src_aspect / view_aspect;
        (-scale_x, -1.0, scale_x, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn telemetry_tracker_computes_fps_avg_and_p99() {
        let mut t = TelemetryTracker::new();
        let mut ns = 1_000_000_000u64;
        t.record_frame(ns);
        // 59 steady 16 ms intervals + 1 spike of 40 ms -> avg ~16.4 ms
        for _ in 0..59 {
            ns += 16_000_000;
            t.record_frame(ns);
        }
        ns += 40_000_000;
        t.record_frame(ns);

        assert_eq!(t.total_frames(), 61);
        assert_eq!(t.sparkline().len(), 60);
        assert!((t.avg_ms() - 16.4).abs() < 0.05);
        assert!((t.fps() - 60.98).abs() < 0.5);
        assert!(t.p99_ms() >= 16.0);
    }

    #[test]
    fn audio_meter_bank_measures_7_1_rms_peak_and_decays() {
        let mut m = AudioMeterBank::new();
        // 16 frames of 8-channel audio with varying levels across channels.
        let mut pcm = vec![0.0f32; 16 * 8];
        for f in 0..16 {
            pcm[f * 8] = 0.5; // L: -6 dBFS
            pcm[f * 8 + 7] = 0.125; // BR: -18 dBFS
        }
        m.push_interleaved(&pcm, 8, 48_000);
        assert!(m.is_active());
        assert_eq!(m.channel_count(), 8);
        assert_eq!(channel_layout_label(m.channel_count()), "7.1");
        assert!((m.peak_db(0) - (-6.02)).abs() < 0.1);
        assert!((m.peak_db(7) - (-18.06)).abs() < 0.1);
        assert!(m.rms_norm(0) > m.rms_norm(7));
        assert!(m.hold_norm(0) >= m.peak_norm(0));

        // Decay clears hold and active state eventually.
        for _ in 0..30 {
            m.decay_frame(0.1);
        }
        assert!(!m.is_active());
        assert!(m.rms_norm(0) < 0.01);
        assert!(m.hold_norm(0) < 0.01);
    }

    #[test]
    fn fit_aspect_rect_letterboxes_and_pillarboxes_accurately() {
        // 16:9 inside 16:9 fills viewport
        let (x0, y0, x1, y1) = fit_aspect_rect(1280, 720, 1920, 1080);
        assert!((x0 + 1.0).abs() < 0.001 && (x1 - 1.0).abs() < 0.001);
        assert!((y0 + 1.0).abs() < 0.001 && (y1 - 1.0).abs() < 0.001);

        // 16:9 inside square -> letterboxed vertically
        let (lx0, ly0, lx1, ly1) = fit_aspect_rect(1000, 1000, 1920, 1080);
        assert!((lx0 + 1.0).abs() < 0.001 && (lx1 - 1.0).abs() < 0.001);
        assert!((ly1 - 0.5625).abs() < 0.002 && (ly0 + 0.5625).abs() < 0.002);

        // 9:16 vertical inside 16:9 -> pillarboxed horizontally
        let (px0, py0, px1, py1) = fit_aspect_rect(1920, 1080, 1080, 1920);
        assert!((py0 + 1.0).abs() < 0.001 && (py1 - 1.0).abs() < 0.001);
        assert!(px1 < 0.35 && px0 > -0.35);
    }
}
