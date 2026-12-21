//! Built-in toggleable 1280x720 Premultiplied-alpha + 440 Hz stereo audio loopback test sender.

use laminar_d3d11::LaminarSender;
use laminar_proto::types::DXGI_FORMAT_B8G8R8A8_UNORM;
use laminar_proto::{qpc_now_ns, AlphaMode, BroadcastMode, ColorSpace};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub const TEST_SENDER_NAME: &str = "Laminar Monitor Test";

pub struct TestSenderHandle {
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl TestSenderHandle {
    pub fn start() -> Result<Self, String> {
        // Verify standalone D3D11 sender creation synchronously so UI errors are immediate.
        let mut sender = LaminarSender::new_standalone(
            TEST_SENDER_NAME,
            BroadcastMode::Dual,
            AlphaMode::Premultiplied,
            ColorSpace::Srgb,
        )?;
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&stop);

        let join = thread::spawn(move || {
            let (w, h) = (640u32, 360u32);
            let mut pixels = vec![0u8; (w * h * 4) as usize];
            let frame_period = Duration::from_secs_f64(1.0 / 60.0);
            let sr = 48_000u32;
            let audio_frames = 800usize; // 60 fps exact chunk @ 48 kHz
            let mut pcm = vec![0.0f32; audio_frames * 2];
            let mut phase = 0.0f64;
            let step_l = std::f64::consts::TAU * 440.0 / sr as f64;
            let step_r = std::f64::consts::TAU * 554.37 / sr as f64; // gentle A4 + C#5 chord
            let mut frame = 0u64;

            while !stop_flag.load(Ordering::Acquire) {
                let t0 = Instant::now();
                frame = frame.wrapping_add(1);
                render_plexus_card(&mut pixels, w, h, frame);
                let ts = qpc_now_ns();
                let _ =
                    sender.submit_cpu_bytes(&pixels, w, h, w * 4, DXGI_FORMAT_B8G8R8A8_UNORM, ts);

                // Gentle -18 dBFS stereo tone modulated slowly so meters breathe visibly.
                let env = (0.5 + 0.5 * (frame as f64 * 0.06).sin()) as f32;
                let amp = 0.14 * (0.35 + 0.65 * env);
                for f in 0..audio_frames {
                    pcm[f * 2] = amp * (phase * step_l).sin() as f32;
                    pcm[f * 2 + 1] = amp * (phase * step_r).sin() as f32;
                    phase += 1.0;
                }
                let _ = sender.submit_audio(&pcm, 2, sr, ts);

                let elapsed = t0.elapsed();
                if elapsed < frame_period {
                    thread::sleep(frame_period - elapsed);
                }
            }
        });

        Ok(Self {
            stop,
            join: Some(join),
        })
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(h) = self.join.take() {
            let _ = h.join();
        }
    }
}

impl Drop for TestSenderHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

fn render_plexus_card(buf: &mut [u8], w: u32, h: u32, frame: u64) {
    let cx = w as f32 * 0.5;
    let cy = h as f32 * 0.5;
    let max_r = (w.min(h) as f32) * 0.44;
    let shift = (frame as f32 * 2.4) % (w as f32);

    for y in 0..h {
        let ny = y as f32 / h.max(1) as f32;
        for x in 0..w {
            let dx = x as f32 - cx;
            let dy = y as f32 - cy;
            let dist = (dx * dx + dy * dy).sqrt();
            // Smooth circular alpha cutout so checkerboard transparency shows clearly.
            let alpha_f = (1.0 - ((dist - max_r + 10.0) / 14.0)).clamp(0.0, 1.0);

            // Plexus Forge electric cyan-blue (#3CA0FF) + deep slate-violet gradient sweep.
            let bar = ((x as f32 + shift) / w as f32) % 1.0;
            let mut rf =
                0.08 + 0.16 * (1.0 - ny) + 0.25 * (bar * std::f32::consts::TAU).sin().max(0.0);
            let mut gf =
                0.28 + 0.36 * (1.0 - ny) + 0.22 * (bar * std::f32::consts::TAU).cos().max(0.0);
            let mut bf = 0.62 + 0.38 * bar;

            // Crisp sweeping accent bar
            if y > h * 3 / 4 && y < h * 3 / 4 + 12 && (x as f32) < (bar * w as f32) {
                rf = 0.92;
                gf = 0.97;
                bf = 1.0;
            }
            // Subtle outer ring accent (#3CA0FF)
            if (dist - (max_r - 12.0)).abs() < 2.2 {
                rf = 0.235;
                gf = 0.627;
                bf = 1.0;
            }

            let idx = ((y * w + x) * 4) as usize;
            // Premultiplied BGRA8
            buf[idx] = (bf.clamp(0.0, 1.0) * alpha_f * 255.0).round() as u8;
            buf[idx + 1] = (gf.clamp(0.0, 1.0) * alpha_f * 255.0).round() as u8;
            buf[idx + 2] = (rf.clamp(0.0, 1.0) * alpha_f * 255.0).round() as u8;
            buf[idx + 3] = (alpha_f * 255.0).round() as u8;
        }
    }
}
