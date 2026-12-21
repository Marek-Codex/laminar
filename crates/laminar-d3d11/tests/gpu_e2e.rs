//! Hardware-GPU end-to-end integration tests for Laminar Native v1, Spout2 wire interop,
//! HDR16F + live resize, dual-mode deduplication, and lazy cross-GPU staging fallback.

use laminar_d3d11::{LaminarReceiver, LaminarSender, PollStatus, SenderSelector};
use laminar_proto::types::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT};
use laminar_proto::{discover_streams, AlphaMode, BroadcastMode, ColorSpace, ProtocolKind};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

struct ChildGuard(Child);
impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn find_laminar_cli() -> PathBuf {
    let exe = std::env::current_exe().expect("current_exe");
    for anc in exe.ancestors() {
        let candidate = anc.join("laminar-cli.exe");
        if candidate.is_file() {
            return candidate;
        }
    }
    panic!(
        "could not locate laminar-cli.exe in ancestors of {}",
        exe.display()
    );
}

fn unique_name(tag: &str) -> String {
    format!("LaminarE2E_{}_{}", tag, std::process::id())
}

fn f32_to_f16_bits(val: f32) -> u16 {
    let bits = val.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xFF) as i32 - 127 + 15;
    let mant = bits & 0x007F_FFFF;
    if exp <= 0 {
        sign
    } else if exp >= 31 {
        sign | 0x7C00
    } else {
        sign | ((exp as u16) << 10) | ((mant >> 13) as u16)
    }
}

fn f16_bits_to_f32(h: u16) -> f32 {
    let sign = ((h & 0x8000) as u32) << 16;
    let exp = ((h >> 10) & 0x1F) as i32;
    let mant = (h & 0x03FF) as u32;
    let bits = if exp == 0 {
        if mant == 0 {
            sign
        } else {
            let mut m = mant;
            let mut e = -14i32;
            while (m & 0x0400) == 0 {
                m <<= 1;
                e -= 1;
            }
            m &= 0x03FF;
            sign | (((e + 127) as u32) << 23) | (m << 13)
        }
    } else if exp == 31 {
        sign | 0x7F80_0000 | (mant << 13)
    } else {
        sign | (((exp - 15 + 127) as u32) << 23) | (mant << 13)
    };
    f32::from_bits(bits)
}

#[test]
fn e2e_laminar_native_cli_subprocess_video_and_audio() {
    let name = unique_name("NativeCli");
    let cli = find_laminar_cli();
    let child = Command::new(cli)
        .args([
            "test-send",
            "--name",
            &name,
            "--width",
            "128",
            "--height",
            "72",
            "--fps",
            "60",
            "--frames",
            "120",
            "--mode",
            "laminar",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn laminar-cli test-send");
    let mut _guard = ChildGuard(child);

    let mut receiver = LaminarReceiver::new_standalone().expect("standalone receiver");
    let selector = SenderSelector::Pinned(name.clone());

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut got_meta = None;
    let mut audio_samples = Vec::new();
    let mut total_audio_frames = 0usize;
    let mut sample_rate = 0u32;
    let mut channels = 0u32;

    while Instant::now() < deadline {
        if let PollStatus::Updated(meta) = receiver.poll_frame(&selector) {
            got_meta = Some(meta);
        }
        if let Some(am) = receiver.poll_audio(&mut audio_samples, 4096) {
            total_audio_frames += am.frames;
            sample_rate = am.sample_rate;
            channels = am.channels;
        }
        if got_meta.is_some() && total_audio_frames > 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }

    let meta = got_meta.expect("expected at least one Laminar Native video frame");
    assert_eq!(meta.protocol, ProtocolKind::LaminarV1);
    assert_eq!(meta.width, 128);
    assert_eq!(meta.height, 72);
    assert_eq!(meta.alpha_mode, AlphaMode::Premultiplied);
    assert_eq!(meta.color_space, ColorSpace::Srgb);
    assert!(!meta.cross_gpu_fallback);

    let mut pixels = Vec::new();
    receiver
        .readback_current_cpu(&mut pixels)
        .expect("readback_current_cpu");
    assert_eq!(pixels.len(), 128 * 72 * 4);
    let nonzero = pixels.iter().filter(|&&b| b != 0).count();
    assert!(
        nonzero > 1000,
        "expected animated non-zero pixels, got {nonzero}"
    );

    assert!(total_audio_frames > 0, "expected synced audio frames");
    assert_eq!(sample_rate, 48_000);
    assert_eq!(channels, 2);
    let peak = audio_samples
        .iter()
        .fold(0.0f32, |acc, &s| acc.max(s.abs()));
    assert!(
        peak > 0.01,
        "expected non-silent 440 Hz test tone, peak={peak}"
    );
}

#[test]
fn e2e_hdr16f_and_live_resize() {
    let name = unique_name("HdrResize");
    let mut sender = LaminarSender::new_standalone(
        &name,
        BroadcastMode::LaminarOnly,
        AlphaMode::Premultiplied,
        ColorSpace::HdrScRgb,
    )
    .expect("standalone sender");
    let mut receiver = LaminarReceiver::new_standalone().expect("standalone receiver");
    let selector = SenderSelector::Pinned(name);

    // Phase 1: 64x64 RGBA16F with HDR value > 1.0 (2.5).
    let (w1, h1) = (64u32, 64u32);
    let mut hdr_frame1 = vec![0u8; (w1 * h1 * 8) as usize];
    let r_bits = f32_to_f16_bits(2.5).to_le_bytes();
    let g_bits = f32_to_f16_bits(1.25).to_le_bytes();
    let b_bits = f32_to_f16_bits(0.5).to_le_bytes();
    let a_bits = f32_to_f16_bits(1.0).to_le_bytes();
    for px in hdr_frame1.as_chunks_mut::<8>().0 {
        px[0..2].copy_from_slice(&r_bits);
        px[2..4].copy_from_slice(&g_bits);
        px[4..6].copy_from_slice(&b_bits);
        px[6..8].copy_from_slice(&a_bits);
    }

    sender
        .submit_cpu_bytes(
            &hdr_frame1,
            w1,
            h1,
            w1 * 8,
            DXGI_FORMAT_R16G16B16A16_FLOAT,
            1_000_000,
        )
        .expect("submit HDR frame 1");

    let PollStatus::Updated(meta1) = receiver.poll_frame(&selector) else {
        panic!("expected Updated for HDR frame 1");
    };
    assert_eq!(meta1.width, 64);
    assert_eq!(meta1.height, 64);
    assert_eq!(meta1.dxgi_format, DXGI_FORMAT_R16G16B16A16_FLOAT);
    assert_eq!(meta1.color_space, ColorSpace::HdrScRgb);

    let mut out1 = Vec::new();
    receiver
        .readback_current_cpu(&mut out1)
        .expect("readback HDR 1");
    let r_got = f16_bits_to_f32(u16::from_le_bytes([out1[0], out1[1]]));
    let g_got = f16_bits_to_f32(u16::from_le_bytes([out1[2], out1[3]]));
    assert!((r_got - 2.5).abs() < 0.01, "expected R≈2.5, got {r_got}");
    assert!((g_got - 1.25).abs() < 0.01, "expected G≈1.25, got {g_got}");

    // Phase 2: live resize to 128x96 with R=3.0.
    let (w2, h2) = (128u32, 96u32);
    let mut hdr_frame2 = vec![0u8; (w2 * h2 * 8) as usize];
    let r2_bits = f32_to_f16_bits(3.0).to_le_bytes();
    for px in hdr_frame2.as_chunks_mut::<8>().0 {
        px[0..2].copy_from_slice(&r2_bits);
        px[2..4].copy_from_slice(&g_bits);
        px[4..6].copy_from_slice(&b_bits);
        px[6..8].copy_from_slice(&a_bits);
    }

    sender
        .submit_cpu_bytes(
            &hdr_frame2,
            w2,
            h2,
            w2 * 8,
            DXGI_FORMAT_R16G16B16A16_FLOAT,
            2_000_000,
        )
        .expect("submit HDR frame 2");

    let PollStatus::Updated(meta2) = receiver.poll_frame(&selector) else {
        panic!("expected Updated for resized HDR frame 2");
    };
    assert_eq!(meta2.width, 128);
    assert_eq!(meta2.height, 96);

    let mut out2 = Vec::new();
    receiver
        .readback_current_cpu(&mut out2)
        .expect("readback HDR 2");
    let center = ((48 * 128 + 64) * 8) as usize;
    let r2_got = f16_bits_to_f32(u16::from_le_bytes([out2[center], out2[center + 1]]));
    assert!((r2_got - 3.0).abs() < 0.01, "expected R≈3.0, got {r2_got}");
}

#[test]
fn e2e_spout2_only_wire_interop() {
    let name = unique_name("Spout2Only");
    let (w, h) = (160u32, 90u32);
    let mut sender = LaminarSender::new_standalone(
        &name,
        BroadcastMode::Spout2Only,
        AlphaMode::Premultiplied,
        ColorSpace::Srgb,
    )
    .expect("standalone Spout2 sender");

    let mut bgra = vec![0u8; (w * h * 4) as usize];
    for px in bgra.as_chunks_mut::<4>().0 {
        px.copy_from_slice(&[200, 120, 45, 255]); // B, G, R, A
    }
    sender
        .submit_cpu_bytes(&bgra, w, h, w * 4, DXGI_FORMAT_B8G8R8A8_UNORM, 1000)
        .expect("submit Spout2 frame");

    let streams = discover_streams();
    let entry = streams
        .iter()
        .find(|s| s.name == name)
        .expect("Spout2 sender should appear in discover_streams()");
    assert_eq!(entry.protocol, ProtocolKind::Spout2);
    assert!(!entry.also_spout2);
    assert_eq!(entry.width, w);
    assert_eq!(entry.height, h);

    let mut receiver = LaminarReceiver::new_standalone().expect("standalone receiver");
    let selector = SenderSelector::Pinned(name.clone());
    let PollStatus::Updated(meta) = receiver.poll_frame(&selector) else {
        panic!("expected Updated from Spout2 sender");
    };
    assert_eq!(meta.protocol, ProtocolKind::Spout2);
    assert_eq!(meta.width, w);
    assert_eq!(meta.height, h);

    let mut out = Vec::new();
    receiver
        .readback_current_cpu(&mut out)
        .expect("readback Spout2");
    assert_eq!(&out[0..4], &[200, 120, 45, 255]);

    drop(sender);
    let after = discover_streams();
    assert!(
        !after.iter().any(|s| s.name == name),
        "dropped Spout2 sender should be removed from discovery"
    );
    assert_eq!(receiver.poll_frame(&selector), PollStatus::Disconnected);
}

#[test]
fn e2e_dual_dedup_and_cross_gpu_staging_fallback() {
    let name = unique_name("DualFallback");
    let (w, h) = (96u32, 64u32);
    let mut sender = LaminarSender::new_standalone(
        &name,
        BroadcastMode::Dual,
        AlphaMode::Straight,
        ColorSpace::Srgb,
    )
    .expect("standalone Dual sender");

    let mut frame1 = vec![0u8; (w * h * 4) as usize];
    for px in frame1.as_chunks_mut::<4>().0 {
        px.copy_from_slice(&[10, 220, 90, 255]);
    }
    sender
        .submit_cpu_bytes(&frame1, w, h, w * 4, DXGI_FORMAT_B8G8R8A8_UNORM, 1_000)
        .expect("submit dual frame 1");

    // Verify discover_streams() deduplicates Dual senders into a single merged entry.
    let matches: Vec<_> = discover_streams()
        .into_iter()
        .filter(|s| s.name == name)
        .collect();
    assert_eq!(
        matches.len(),
        1,
        "Dual sender must be deduplicated to 1 entry"
    );
    assert_eq!(matches[0].protocol, ProtocolKind::LaminarV1);
    assert!(matches[0].also_spout2);

    // Force cross-GPU staging fallback on receiver: first poll sends staging request,
    // next sender submit activates the lazy staging mirror, second poll reads via staging.
    let mut receiver = LaminarReceiver::new_standalone().expect("standalone receiver");
    receiver.set_force_cross_gpu_fallback(true);
    let selector = SenderSelector::Pinned(name);

    assert_eq!(receiver.poll_frame(&selector), PollStatus::NoNewFrame);

    let mut frame2 = vec![0u8; (w * h * 4) as usize];
    for px in frame2.as_chunks_mut::<4>().0 {
        px.copy_from_slice(&[240, 30, 180, 255]);
    }
    sender
        .submit_cpu_bytes(&frame2, w, h, w * 4, DXGI_FORMAT_B8G8R8A8_UNORM, 2_000)
        .expect("submit dual frame 2 with staging active");

    let PollStatus::Updated(meta) = receiver.poll_frame(&selector) else {
        panic!("expected Updated via cross-GPU staging fallback");
    };
    assert!(meta.cross_gpu_fallback);
    assert_eq!(meta.alpha_mode, AlphaMode::Straight);

    let mut out = Vec::new();
    receiver
        .readback_current_cpu(&mut out)
        .expect("readback staging");
    assert_eq!(&out[0..4], &[240, 30, 180, 255]);
    let last = out.len() - 4;
    assert_eq!(&out[last..], &[240, 30, 180, 255]);
}

#[test]
fn e2e_concurrent_audio_sender_and_multichannel_5_1() {
    let name = unique_name("Audio51");
    let (w, h) = (64u32, 36u32);
    let mut sender = LaminarSender::new_standalone(
        &name,
        BroadcastMode::Dual,
        AlphaMode::Premultiplied,
        ColorSpace::Srgb,
    )
    .expect("standalone Dual sender");
    let audio_tx = sender.audio_sender();

    // Publish initial video frame so generation becomes active.
    let frame = vec![0x7Fu8; (w * h * 4) as usize];
    sender
        .submit_cpu_bytes(&frame, w, h, w * 4, DXGI_FORMAT_B8G8R8A8_UNORM, 1_000)
        .expect("submit initial video frame");

    // Push 6-channel (5.1) 48 kHz interleaved float32 audio from a separate thread.
    let channels = 6usize;
    let frames = 256usize;
    let mut expected = Vec::with_capacity(frames * channels);
    for f in 0..frames {
        for c in 0..channels {
            expected.push((f as f32 * 0.001) + (c as f32 * 0.1));
        }
    }
    let expected_clone = expected.clone();
    let audio_thread = std::thread::spawn(move || {
        audio_tx
            .submit_audio(&expected_clone, channels as u32, 48_000, 42_000)
            .expect("concurrent 5.1 submit_audio");
    });

    // Simultaneously submit another video frame on the sender thread.
    sender
        .submit_cpu_bytes(&frame, w, h, w * 4, DXGI_FORMAT_B8G8R8A8_UNORM, 2_000)
        .expect("submit second video frame");
    audio_thread.join().expect("audio thread join");

    let mut receiver = LaminarReceiver::new_standalone().expect("standalone receiver");
    let selector = SenderSelector::Pinned(name);
    let PollStatus::Updated(meta) = receiver.poll_frame(&selector) else {
        panic!("expected Updated frame");
    };
    assert!(meta.has_audio);

    let mut got_audio = Vec::new();
    let chunk = receiver
        .poll_audio(&mut got_audio, 1024)
        .expect("expected 5.1 audio chunk");
    assert_eq!(chunk.channels, 6);
    assert_eq!(chunk.sample_rate, 48_000);
    assert_eq!(chunk.frames, frames);
    assert_eq!(chunk.timestamp_ns, 42_000);
    assert_eq!(got_audio, expected);
}
